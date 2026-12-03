package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/url"
	"strings"
)

var ErrRemoteModeHostActionDisabled = errors.New("host-local action is disabled in remote Runtime mode")

type RemoteState struct {
	Mode            string `json:"mode"`
	RemoteURL       string `json:"remoteUrl"`
	TokenConfigured bool   `json:"tokenConfigured"`
	Connected       bool   `json:"connected"`
	LastError       string `json:"lastError"`
}

func normalizeRemoteURL(raw string) (string, error) {
	raw = strings.TrimSpace(raw)
	u, err := url.Parse(raw)
	if err != nil || u == nil || (strings.ToLower(u.Scheme) != "http" && strings.ToLower(u.Scheme) != "https") ||
		u.Hostname() == "" || u.User != nil || u.ForceQuery || u.RawQuery != "" || strings.Contains(raw, "#") ||
		(u.EscapedPath() != "" && u.EscapedPath() != "/") || strings.HasSuffix(u.Host, ":") {
		return "", errors.New("remote URL must be an HTTP(S) origin without credentials, path, query or fragment")
	}
	host := strings.ToLower(u.Host)
	if zone := strings.IndexByte(u.Host, '%'); zone >= 0 {
		host = strings.ToLower(u.Host[:zone]) + u.Host[zone:]
	}
	origin := url.URL{Scheme: strings.ToLower(u.Scheme), Host: host}
	return origin.String(), nil
}

func (m *Manager) IsRemoteMode() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.runtimeMode == "remote"
}

func (m *Manager) ActiveEndpoint() string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.Endpoint
}

func (m *Manager) loadRemoteConfig() error {
	_, config, err := m.readDeviceConfig()
	if err != nil {
		return err
	}
	mode, endpoint := "local", ""
	if raw, ok := config.fields["runtime_mode"]; ok {
		if err := json.Unmarshal(raw, &mode); err != nil {
			return err
		}
	}
	if raw, ok := config.fields["remote_url"]; ok {
		if err := json.Unmarshal(raw, &endpoint); err != nil {
			return err
		}
	}
	if mode != "local" && mode != "remote" {
		return errors.New("runtime_mode must be local or remote")
	}
	if endpoint != "" || mode == "remote" {
		endpoint, err = normalizeRemoteURL(endpoint)
		if err != nil {
			return err
		}
	}
	m.runtimeMode, m.remoteURL = mode, endpoint
	if mode == "remote" {
		m.Endpoint = endpoint
	}
	return nil
}

func (m *Manager) RemoteState(ctx context.Context, health HealthInfo, healthErr error) RemoteState {
	m.mu.Lock()
	state := RemoteState{Mode: m.runtimeMode, RemoteURL: m.remoteURL, LastError: m.lastRemoteError}
	current := health.sessionGeneration == m.sessionGeneration && health.endpoint == m.Endpoint
	m.mu.Unlock()
	if state.Mode == "" {
		state.Mode = "local"
	}
	if state.RemoteURL != "" {
		token, err := m.readRemoteToken(ctx, state.RemoteURL)
		state.TokenConfigured = err == nil && token != nil && *token != ""
		if err != nil {
			state.LastError = "Cannot read remote Runtime credential"
		}
	}
	if state.Mode == "remote" {
		state.Connected = current && healthErr == nil && health.Server == "respire" && state.TokenConfigured
		if healthErr == nil && !current {
			state.LastError = "Runtime session changed; refresh connection state"
		}
		if healthErr != nil {
			state.LastError = safeRemoteError(healthErr)
		}
		if state.Connected {
			state.LastError = ""
		}
	}
	return state
}

func (m *Manager) ConfigureRemote(ctx context.Context, mode, rawURL, token string) (RemoteState, error) {
	m.remoteConfigMu.Lock()
	defer m.remoteConfigMu.Unlock()
	if mode != "local" && mode != "remote" {
		return RemoteState{}, errors.New("mode must be local or remote")
	}
	endpoint := strings.TrimSpace(rawURL)
	var err error
	if endpoint != "" || mode == "remote" {
		endpoint, err = normalizeRemoteURL(endpoint)
		if err != nil {
			return RemoteState{}, err
		}
	}
	if token != "" && (endpoint == "" || !validRemoteToken(token)) {
		return RemoteState{}, errors.New("remote token requires an endpoint and no whitespace, controls or commas")
	}
	var previous *string
	if token != "" {
		previous, err = m.readRemoteToken(ctx, endpoint)
		if err != nil {
			return RemoteState{}, err
		}
		if err = m.replaceRemoteToken(ctx, endpoint, previous, &token); err != nil {
			return RemoteState{}, err
		}
	}
	edit, err := m.updateDeviceConfig(ctx, map[string]string{"runtime_mode": mode, "remote_url": endpoint})
	if err != nil {
		if token != "" {
			err = errors.Join(err, m.replaceRemoteToken(context.WithoutCancel(ctx), endpoint, &token, previous))
		}
		return RemoteState{}, err
	}
	m.mu.Lock()
	if err := ctx.Err(); err != nil {
		m.mu.Unlock()
		err = errors.Join(err, edit.restore(context.WithoutCancel(ctx)))
		if token != "" {
			err = errors.Join(err, m.replaceRemoteToken(context.WithoutCancel(ctx), endpoint, &token, previous))
		}
		return RemoteState{}, err
	}
	changed := m.runtimeMode != mode || m.remoteURL != endpoint || token != "" && mode == "remote"
	if changed {
		m.resetRuntimeSessionLocked()
	}
	if m.localEndpoint == "" {
		m.localEndpoint = m.Endpoint
	}
	m.runtimeMode, m.remoteURL = mode, endpoint
	m.Endpoint = m.localEndpoint
	if mode == "remote" {
		m.Endpoint = endpoint
	}
	generation := m.sessionGeneration
	m.mu.Unlock()
	var health HealthInfo
	var healthErr error
	if mode == "remote" {
		health, _, healthErr = m.Health(ctx)
		m.mu.Lock()
		if generation == m.sessionGeneration {
			m.lastRemoteError = safeRemoteError(healthErr)
		}
		m.mu.Unlock()
	}
	return m.RemoteState(ctx, health, healthErr), nil
}

func (m *Manager) ClearRemoteToken(ctx context.Context, rawURL string) error {
	endpoint, err := normalizeRemoteURL(rawURL)
	if err != nil {
		return err
	}
	m.remoteConfigMu.Lock()
	defer m.remoteConfigMu.Unlock()
	previous, err := m.readRemoteToken(ctx, endpoint)
	if err != nil || previous == nil {
		return err
	}
	if err := m.replaceRemoteToken(ctx, endpoint, previous, nil); err != nil {
		return err
	}
	m.mu.Lock()
	if m.runtimeMode == "remote" && m.remoteURL == endpoint {
		m.resetRuntimeSessionLocked()
	}
	m.mu.Unlock()
	return nil
}

func (m *Manager) resetRuntimeSessionLocked() {
	if m.taskCancel != nil {
		m.taskCancel()
	}
	if m.sessionCancel != nil {
		m.sessionCancel()
	}
	m.sessionGeneration++
	m.sessionContext, m.sessionCancel = context.WithCancel(context.Background())
	m.directRuntime = HealthInfo{}
	m.lastRemoteError = ""
}
