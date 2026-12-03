package host

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func lanTestManager(t *testing.T) *Manager {
	t.Helper()
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(root, "runtime"), 0700); err != nil {
		t.Fatal(err)
	}
	return &Manager{DataRoot: root, Root: root, localClient: &http.Client{}, hostAuthority: &hostAuthorityFixture{}}
}

func lanTestWrite(t *testing.T, m *Manager, name, value string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(m.DataRoot, name), []byte(value), 0600); err != nil {
		t.Fatal(err)
	}
}

func lanTestNoEnv(t *testing.T) {
	t.Helper()
	value, present := os.LookupEnv("RSRS_RPC_TOKEN")
	if err := os.Unsetenv("RSRS_RPC_TOKEN"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if present {
			os.Setenv("RSRS_RPC_TOKEN", value)
		} else {
			os.Unsetenv("RSRS_RPC_TOKEN")
		}
	})
}

func TestAllowLanConfigAndLaunch(t *testing.T) {
	m := lanTestManager(t)
	for _, tc := range []struct {
		body             string
		enabled, invalid bool
	}{
		{`{}`, false, false}, {`{"allow_lan":true}`, true, false},
		{`{"allow_lan":false}`, false, false}, {`{"allow_lan":null}`, false, true},
		{`{"allow_lan":"true"}`, false, true}, {`[]`, false, true}, {`{`, false, true},
	} {
		lanTestWrite(t, m, "client.json", tc.body)
		got, err := m.AllowLanConfigured()
		if got != tc.enabled || (err != nil) != tc.invalid {
			t.Fatalf("%s: %v, %v", tc.body, got, err)
		}
		cmd, err := m.servingCommand("rsrs-runtime", "127.0.0.1", "15169", "")
		if (err != nil) != tc.invalid {
			t.Fatalf("launch %s: %v", tc.body, err)
		}
		if err == nil && (slices.Contains(cmd.Args, "--allow-lan") != tc.enabled || cmd.Args[3] != "127.0.0.1") {
			t.Fatalf("unexpected launch: %v", cmd.Args)
		}
	}
	if err := os.Remove(filepath.Join(m.DataRoot, "client.json")); err != nil {
		t.Fatal(err)
	}
	if enabled, err := m.AllowLanConfigured(); err != nil || enabled {
		t.Fatalf("absent: %v %v", enabled, err)
	}
}

func TestLocalLanTokenSource(t *testing.T) {
	lanTestNoEnv(t)
	m := lanTestManager(t)
	valid := "v1:sha256:" + strings.Repeat("a", 32) + ":" + strings.Repeat("B", 64)
	for _, tc := range []struct {
		record, source string
		invalid        bool
	}{
		{valid, "hash", false}, {valid + "\n", "hash", false}, {valid + "\r\n", "", true},
		{strings.Replace(valid, "a", "z", 1), "", true}, {valid + ":", "", true}, {strings.Repeat("a", 513), "", true},
	} {
		lanTestWrite(t, m, "runtime/lan_token.hash", tc.record)
		source, err := m.LocalLanTokenSource()
		if source != tc.source || (err != nil) != tc.invalid {
			t.Fatalf("source %q, err %v", source, err)
		}
	}
	for _, token := range []string{"", "short", strings.Repeat("x", 32) + " ", strings.Repeat("x", 32) + ",", strings.Repeat("x", 32) + "\x7f"} {
		t.Setenv("RSRS_RPC_TOKEN", token)
		if _, err := m.LocalLanTokenSource(); err == nil {
			t.Fatal("invalid environment token accepted")
		}
	}
	t.Setenv("RSRS_RPC_TOKEN", strings.Repeat("\u00e9", 32))
	if source, err := m.LocalLanTokenSource(); err != nil || source != "env" {
		t.Fatalf("env precedence: %s %v", source, err)
	}
}

func TestLanTokenRejectsLinksAndDirectories(t *testing.T) {
	lanTestNoEnv(t)
	for _, ancestor := range []bool{false, true} {
		m := lanTestManager(t)
		if ancestor {
			target := filepath.Join(m.DataRoot, "real")
			if err := os.Rename(filepath.Join(m.DataRoot, "runtime"), target); err != nil {
				t.Fatal(err)
			}
			if err := os.Symlink(target, filepath.Join(m.DataRoot, "runtime")); err != nil {
				t.Skipf("symlinks unavailable: %v", err)
			}
		} else {
			lanTestWrite(t, m, "target", "unused")
			if err := os.Symlink(filepath.Join(m.DataRoot, "target"), filepath.Join(m.DataRoot, "runtime/lan_token.hash")); err != nil {
				t.Skipf("symlinks unavailable: %v", err)
			}
		}
		if _, err := m.LocalLanTokenSource(); err == nil {
			t.Fatalf("link accepted, ancestor=%v", ancestor)
		}
	}
}

func TestLanStateAndStoppedTransaction(t *testing.T) {
	lanTestNoEnv(t)
	m := lanTestManager(t)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(503) }))
	server.Close()
	m.Endpoint = server.URL
	lanTestWrite(t, m, "client.json", "{\n  \"custom\": 7, \"allow_lan\": true\n}\n")
	lanTestWrite(t, m, "runtime/lan_token.hash", "corrupt")
	state := m.LanState(context.Background(), HealthInfo{}, errors.New("offline"))
	if !state.LanConfigured || state.LanTokenSource != "invalid" || state.RuntimeRunning {
		t.Fatalf("%+v", state)
	}
	if _, err := m.SetAllowLan(context.Background(), true); err == nil {
		t.Fatal("enabled with corrupt token")
	}
	state, err := m.SetAllowLan(context.Background(), false)
	if err != nil || state.LanEnabled || state.LanConfigured || state.Restarted {
		t.Fatalf("disable: %+v %v", state, err)
	}
	lanTestWrite(t, m, "runtime/lan_token.hash", "v1:sha256:"+strings.Repeat("a", 32)+":"+strings.Repeat("b", 64))
	state, err = m.SetAllowLan(context.Background(), true)
	if err != nil || !state.LanConfigured || state.RuntimeRunning {
		t.Fatalf("enable: %+v %v", state, err)
	}
	raw, err := os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || !bytes.Contains(raw, []byte(`"custom": 7`)) {
		t.Fatalf("custom setting lost: %s %v", raw, err)
	}
	health := HealthInfo{InstallationRoot: m.DataRoot, LanTokenSource: "env", LanEnabled: false}
	state = m.LanState(context.Background(), health, nil)
	if state.LanEnabled || !state.LanConfigured || !state.RuntimeRunning || state.LanTokenSource != "env" {
		t.Fatalf("live: %+v", state)
	}
}

func TestLanStateFallsBackWhenHealthTokenSourceIsEmpty(t *testing.T) {
	lanTestNoEnv(t)
	for _, tc := range []struct {
		name, record, source string
	}{
		{"missing", "", "none"},
		{"hash", "v1:sha256:" + strings.Repeat("a", 32) + ":" + strings.Repeat("b", 64), "hash"},
		{"invalid", "corrupt", "invalid"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := lanTestManager(t)
			if tc.record != "" {
				lanTestWrite(t, m, "runtime/lan_token.hash", tc.record)
			}
			health := HealthInfo{InstallationRoot: m.DataRoot, LanEnabled: true}
			state := m.LanState(context.Background(), health, nil)
			if state.LanTokenSource != tc.source || !state.RuntimeRunning || !state.LanEnabled {
				t.Fatalf("healthy Runtime with empty token source: %+v", state)
			}
		})
	}
}

func TestLanRestartFailureRestoresExactBytes(t *testing.T) {
	m := lanTestManager(t)
	original := []byte("{\n\t\"allow_lan\": false, \"keep\": 2\n}\n")
	lanTestWrite(t, m, "client.json", string(original))
	health := HealthInfo{Server: "respire", Protocol: 1, PID: 1, InstallationRoot: m.DataRoot,
		Exe: filepath.Join(m.DataRoot, "runtime", "rsrs-runtime"), LanTokenSource: "hash", InstanceID: "original"}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { json.NewEncoder(w).Encode(health) }))
	defer server.Close()
	m.Endpoint = server.URL
	if _, err := m.SetAllowLan(context.Background(), true); err == nil {
		t.Fatal("invalid running identity accepted")
	}
	actual, err := os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || !bytes.Equal(original, actual) {
		t.Fatalf("rollback: %q %v", actual, err)
	}
}

func TestLanRollbackReacquiresExpiredExclusion(t *testing.T) {
	m := lanTestManager(t)
	original, candidate := []byte("{\"allow_lan\":false}\n"), []byte("{\"allow_lan\":true}")
	lanTestWrite(t, m, "client.json", string(candidate))
	health := HealthInfo{Server: "respire", Protocol: 1, PID: 1, InstallationRoot: m.DataRoot,
		Exe: filepath.Join(m.DataRoot, "runtime", "rsrs-runtime"), InstanceID: "original"}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { json.NewEncoder(w).Encode(health) }))
	defer server.Close()
	m.Endpoint = server.URL
	expired, cancel := context.WithCancel(context.Background())
	cancel()
	edit := deviceConfigEdit{path: filepath.Join(m.DataRoot, "client.json"), original: original, candidate: candidate}
	competitor, err := m.lockRuntimeTakeover(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := m.restartLanRuntime(expired, expired, health, edit, true); !errors.Is(err, errFixtureOwnershipBusy) {
		t.Fatalf("rollback did not require fresh exclusion: %v", err)
	}
	actual, err := os.ReadFile(edit.path)
	if err != nil || !bytes.Equal(actual, candidate) {
		t.Fatalf("rollback wrote without exclusion: %q %v", actual, err)
	}
	if err := competitor.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := m.restartLanRuntime(expired, expired, health, edit, true); err == nil {
		t.Fatal("failed restart reported success")
	}
	actual, err = os.ReadFile(edit.path)
	if err != nil || !bytes.Equal(actual, original) {
		t.Fatalf("expired lock rollback: %q %v", actual, err)
	}
	if len(m.hostAuthority.(*hostAuthorityFixture).held) != 0 {
		t.Fatal("recovery exclusion retained")
	}
}
