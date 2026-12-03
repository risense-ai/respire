package host

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
)

func (m *Manager) ResetLanToken(ctx context.Context) (string, error) {
	data, err := m.manageLanToken(ctx, http.MethodPost, "/api/runtime/lan-token/reset")
	if err != nil {
		return "", err
	}
	defer clear(data)
	var result struct {
		Token string `json:"token"`
	}
	if json.Unmarshal(data, &result) != nil || !validLanToken(result.Token) {
		return "", errors.New("LAN token reset outcome is unconfirmed: invalid Runtime response")
	}
	return result.Token, nil
}

func (m *Manager) RevokeLanToken(ctx context.Context) error {
	_, err := m.manageLanToken(ctx, http.MethodDelete, "/api/runtime/lan-token")
	return err
}

func (m *Manager) verifyInstalledLanRuntime(active HealthInfo) error {
	if active.Server != "respire" || active.Protocol != 1 || active.PID == 0 {
		return errors.New("Invalid local Runtime health")
	}
	if !samePath(active.InstallationRoot, m.DataRoot) ||
		!runtimeInstanceID.MatchString(active.InstanceID) || !m.Owns(active.Exe) {
		return errors.New("Cannot verify the local Runtime identity")
	}
	info, err := m.Installed()
	if err != nil {
		return fmt.Errorf("Cannot read the installed Runtime: %w", err)
	}
	if err := m.verifyInstalled(info); err != nil {
		return err
	}
	if err := m.verifySelectedHealth(active, info); err != nil {
		return err
	}
	if active.ImageSHA256 != info.SHA256 {
		return errors.New("Runtime image digest does not match the installed Runtime")
	}
	return nil
}

func (m *Manager) manageLanToken(ctx context.Context, method, path string) ([]byte, error) {
	if m.IsRemoteMode() {
		return nil, ErrRemoteModeHostActionDisabled
	}
	release, err := m.holdProfile()
	if err != nil {
		return nil, err
	}
	defer release()
	_, port, err := m.runtimeAccountEndpoint()
	if err != nil {
		return nil, err
	}
	var verifiedHealth atomic.Pointer[HealthInfo]
	var connection atomic.Pointer[net.TCPConn]
	dialer := &net.Dialer{}
	transport := &http.Transport{Proxy: nil, MaxConnsPerHost: 1, MaxIdleConnsPerHost: 1,
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			if active := verifiedHealth.Load(); active != nil {
				if err := verifyLanListenerPID(active.PID, port); err != nil {
					return nil, err
				}
				if err := verifyHostProcess(*active); err != nil {
					return nil, err
				}
			}
			conn, err := dialer.DialContext(ctx, network, address)
			if err != nil {
				return nil, err
			}
			if active := verifiedHealth.Load(); active != nil {
				if err := verifyLanConnectionPID(active.PID, conn); err != nil {
					conn.Close()
					return nil, err
				}
			}
			connection.Store(conn.(*net.TCPConn))
			return conn, nil
		}}
	defer transport.CloseIdleConnections()
	client := &http.Client{Transport: transport, Timeout: 10 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	endpoint := "http://127.0.0.1:" + strconv.FormatUint(port, 10)
	if m.lanRuntimeVerifier != nil {
		if err := m.lanRuntimeVerifier(ctx); err != nil {
			return nil, err
		}
	} else {
		data, err := localRequest(ctx, client, endpoint, http.MethodGet, "/api/health", nil)
		if IsUnavailable(err) {
			return nil, errors.New("Runtime is not running")
		}
		if err != nil {
			return nil, fmt.Errorf("Cannot verify the local Runtime health: %w", err)
		}
		var active HealthInfo
		if err := json.Unmarshal(data, &active); err != nil {
			return nil, err
		}
		if err := m.verifyInstalledLanRuntime(active); err != nil {
			return nil, err
		}
		if err := verifyLanListenerPID(active.PID, port); err != nil {
			return nil, err
		}
		if err := verifyLanConnectionPID(active.PID, connection.Load()); err != nil {
			return nil, err
		}
		verifiedHealth.Store(&active)
	}
	raw, err := m.readLanCredential("token", 65536)
	if err != nil {
		return nil, fmt.Errorf("Cannot read the local Runtime management credential: %w", err)
	}
	token := strings.TrimSpace(string(raw))
	clear(raw)
	if token == "" || strings.ContainsFunc(token, func(r rune) bool { return r <= 32 || r == 127 }) {
		return nil, errors.New("Invalid local Runtime management credential")
	}
	request, err := http.NewRequestWithContext(ctx, method,
		endpoint+path, strings.NewReader("{}"))
	if err != nil {
		return nil, err
	}
	request.Header.Set("Content-Type", "application/json")
	request.Header.Set("Authorization", "Bearer "+token)
	response, err := client.Do(request)
	if err != nil {
		if IsUnavailable(err) {
			return nil, errors.New("Runtime is not running")
		}
		return nil, errors.New("LAN token request outcome is unconfirmed: request interrupted or timed out")
	}
	defer response.Body.Close()
	switch response.StatusCode {
	case http.StatusOK:
		if method != http.MethodPost {
			return nil, errors.New("LAN token revoke outcome is unconfirmed: unexpected Runtime response")
		}
	case http.StatusNoContent:
		if method == http.MethodDelete {
			return nil, nil
		}
		return nil, errors.New("LAN token reset outcome is unconfirmed: empty Runtime response")
	case http.StatusConflict:
		return nil, errors.New("LAN token is managed by RSRS_RPC_TOKEN")
	case http.StatusUnauthorized:
		return nil, errors.New("Runtime rejected the local management credential (401)")
	case http.StatusForbidden:
		return nil, errors.New("Runtime denied loopback LAN token management (403)")
	case http.StatusNotFound:
		return nil, errors.New("Runtime does not support LAN token management (404)")
	default:
		return nil, fmt.Errorf("LAN token request outcome is unconfirmed: Runtime HTTP %d", response.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(response.Body, 4097))
	if err != nil || len(data) > 4096 {
		clear(data)
		return nil, errors.New("LAN token reset outcome is unconfirmed: response could not be read")
	}
	return data, nil
}
