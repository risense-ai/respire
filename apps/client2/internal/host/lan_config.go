package host

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"unicode/utf8"
)

type LanState struct {
	LanEnabled     bool   `json:"lanEnabled"`
	LanConfigured  bool   `json:"lanConfigured"`
	LanTokenSource string `json:"lanTokenSource"`
	RuntimeRunning bool   `json:"runtimeRunning"`
	Restarted      bool   `json:"restarted,omitempty"`
}

func (m *Manager) AllowLanConfigured() (bool, error) {
	_, config, err := m.readDeviceConfig()
	if err != nil {
		return false, err
	}
	var enabled bool
	if raw, ok := config.fields["allow_lan"]; ok {
		err = json.Unmarshal(raw, &enabled)
	}
	return enabled, err
}

func validLanToken(token string) bool {
	return utf8.ValidString(token) && utf8.RuneCountInString(token) >= 32 &&
		!strings.ContainsFunc(token, func(r rune) bool { return r <= 32 || r == 127 || r == ',' })
}

// Inspect ancestors even when the token file does not exist.
func (m *Manager) readLanCredential(name string, limit int64) ([]byte, error) {
	directory, err := deviceProfilePath(filepath.Join(m.DataRoot, "runtime"))
	if err != nil {
		return nil, err
	}
	for current := directory; ; current = filepath.Dir(current) {
		info, err := os.Lstat(current)
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			return nil, err
		}
		if err == nil && (!info.IsDir() || modelUninstallRedirect(info)) {
			return nil, errors.New("LAN credential ancestor is not a plain directory")
		}
		if current == filepath.Dir(current) {
			break
		}
	}
	path := filepath.Join(directory, name)
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || modelUninstallRedirect(info) {
		return nil, errors.New("LAN credential is not a regular file")
	}
	file, err := openLanCredential(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	current, err := file.Stat()
	if err != nil || !current.Mode().IsRegular() || !os.SameFile(info, current) || modelUninstallRedirect(current) {
		return nil, errors.New("LAN credential changed while reading")
	}
	if current.Size() > limit {
		return nil, errors.New("LAN credential exceeds the size limit")
	}
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if int64(len(data)) > limit {
		return nil, errors.New("LAN credential exceeds the size limit")
	}
	return data, err
}

func (m *Manager) LocalLanTokenSource() (string, error) {
	if token, present := os.LookupEnv("RSRS_RPC_TOKEN"); present {
		if !validLanToken(token) {
			return "", errors.New("RSRS_RPC_TOKEN must contain at least 32 characters without ASCII whitespace, controls or commas")
		}
		return "env", nil
	}
	data, err := m.readLanCredential("lan_token.hash", 512)
	if errors.Is(err, os.ErrNotExist) {
		return "none", nil
	}
	if err != nil {
		return "", err
	}
	parts := strings.Split(strings.TrimSuffix(string(data), "\n"), ":")
	if len(parts) != 4 || parts[0] != "v1" || parts[1] != "sha256" || len(parts[2]) != 32 || len(parts[3]) != 64 {
		return "", errors.New("Invalid LAN token hash record")
	}
	for _, part := range parts[2:] {
		if _, err := hex.DecodeString(part); err != nil {
			return "", errors.New("Invalid LAN token hash encoding")
		}
	}
	return "hash", nil
}

func (m *Manager) LanState(ctx context.Context, health HealthInfo, healthErr error) LanState {
	configured, _ := m.AllowLanConfigured()
	state := LanState{LanConfigured: configured, LanEnabled: configured}
	if healthErr == nil && samePath(health.InstallationRoot, m.DataRoot) {
		state.LanEnabled, state.LanTokenSource, state.RuntimeRunning = health.LanEnabled, health.LanTokenSource, true
	}
	if state.LanTokenSource == "" {
		source, err := m.LocalLanTokenSource()
		if err != nil {
			source = "invalid"
		}
		state.LanTokenSource = source
	}
	return state
}

func (m *Manager) servingCommand(image, host, port, launchID string) (*exec.Cmd, error) {
	if m.IsRemoteMode() {
		return nil, ErrRemoteModeHostActionDisabled
	}
	enabled, err := m.AllowLanConfigured()
	if err != nil {
		return nil, err
	}
	cmd := runtimeServingCommand(image, m.DataRoot, host, port, launchID)
	if enabled {
		cmd.Args = append(cmd.Args, "--allow-lan")
	}
	return cmd, nil
}

func (m *Manager) SetAllowLan(ctx context.Context, enabled bool) (state LanState, err error) {
	if m.IsRemoteMode() {
		return state, ErrRemoteModeHostActionDisabled
	}
	recovery, release, err := m.lockLanTakeover(ctx)
	if err != nil {
		return state, err
	}
	defer func() { err = errors.Join(err, release()) }()
	ctx, cancel := context.WithCancel(ctx)
	stop := context.AfterFunc(recovery, cancel)
	defer func() { stop(); cancel() }()
	if err = m.requireNoDeviceMaintenance(); err != nil {
		return state, err
	}
	health, _, healthErr := m.Health(ctx)
	if healthErr != nil && !IsUnavailable(healthErr) {
		return state, healthErr
	}
	running := healthErr == nil
	if running && (!samePath(health.InstallationRoot, m.DataRoot) || !m.Owns(health.Exe)) {
		return state, errors.New("LAN configuration requires an owned Runtime")
	}
	if enabled {
		source := health.LanTokenSource
		if !running {
			source, err = m.LocalLanTokenSource()
			if err != nil {
				return state, err
			}
		}
		if source != "env" && source != "hash" {
			return state, errors.New("Configure a LAN token before enabling LAN access")
		}
	}
	original, config, err := m.readDeviceConfig()
	if err != nil {
		return state, err
	}
	config.fields["allow_lan"] = json.RawMessage(fmt.Sprint(enabled))
	candidate, err := json.MarshalIndent(config.fields, "", "  ")
	if err != nil {
		return state, err
	}
	edit := deviceConfigEdit{path: filepath.Join(m.DataRoot, "client.json"), original: original, candidate: candidate}
	published, err := edit.publish(ctx)
	if err != nil {
		if published {
			err = errors.Join(err, edit.restore(recovery))
		}
		return state, err
	}
	if running && health.LanEnabled != enabled {
		if health, err = m.restartLanRuntime(ctx, recovery, health, edit, enabled); err != nil {
			return state, err
		}
		state = m.LanState(ctx, health, nil)
		state.Restarted = true
		return state, nil
	}
	return m.LanState(ctx, health, healthErr), nil
}
