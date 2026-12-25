package desktop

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
	"time"

	"respire-client2/internal/host"
)

func TestIntegrationsStateAndLegacyCleanup(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	t.Setenv("LOCALAPPDATA", filepath.Join(home, "AppData", "Local"))
	t.Setenv("RSRS_DATA_DIR", filepath.Join(home, ".rsrs"))

	claudeDir := filepath.Join(home, ".claude")
	if err := os.MkdirAll(claudeDir, 0755); err != nil {
		t.Fatal(err)
	}
	claudeMD := filepath.Join(claudeDir, "CLAUDE.md")
	legacy := "# User notes\n\n<!-- respire:begin -->\nold injected prompt\n<!-- respire:end -->\n"
	if err := os.WriteFile(claudeMD, []byte(legacy), 0644); err != nil {
		t.Fatal(err)
	}
	deepseekMD := filepath.Join(home, ".deepseek", "AGENTS.md")
	if err := os.MkdirAll(filepath.Dir(deepseekMD), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(deepseekMD, []byte(legacy), 0644); err != nil {
		t.Fatal(err)
	}

	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Endpoint = "http://127.0.0.1:0"
	m.Root = t.TempDir()
	d := &desktop{m: m}
	handler := d.handler(http.NotFoundHandler())

	// GET /api/integrations-state detects legacy prompt block and lists agents.
	req := httptest.NewRequest(http.MethodGet, "/api/integrations-state", nil)
	rec := httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s", rec.Code, rec.Body.String())
	}
	var stateResp struct {
		OK     bool `json:"ok"`
		Result struct {
			LegacyPrompts struct {
				Count   int      `json:"count"`
				Targets []string `json:"targets"`
			} `json:"legacyPrompts"`
			Targets []integrationTargetView `json:"targets"`
		} `json:"result"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &stateResp); err != nil {
		t.Fatal(err)
	}
	if !stateResp.OK || stateResp.Result.LegacyPrompts.Count != 2 || !slices.Contains(stateResp.Result.LegacyPrompts.Targets, "deepseek") {
		t.Fatalf("expected Claude and DeepSeek legacy blocks, got %+v", stateResp.Result.LegacyPrompts)
	}
	if len(stateResp.Result.Targets) == 0 {
		t.Fatal("expected non-empty targets list")
	}
	dshCount := 0
	for _, target := range stateResp.Result.Targets {
		if target.ID == "deepseek" {
			t.Fatal("DeepSeek must not duplicate dsh")
		}
		if target.ID == "dsh" {
			dshCount++
			if !target.Detected {
				t.Fatal("legacy DeepSeek directory must detect dsh")
			}
		}
	}
	if dshCount != 1 {
		t.Fatalf("expected one dsh target, got %d", dshCount)
	}

	// POST /api/integrations-toggle rejects missing client header.
	req = httptest.NewRequest(http.MethodPost, "/api/integrations-toggle", strings.NewReader(`{"kind":"activity","enable":false}`))
	req.Header.Set("Content-Type", "application/json")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusForbidden {
		t.Fatalf("expected 403, got %d", rec.Code)
	}

	// POST /api/integrations-toggle persists activity flag synchronously.
	req = httptest.NewRequest(http.MethodPost, "/api/integrations-toggle", strings.NewReader(`{"kind":"activity","enable":false}`))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 for activity toggle, got %d: %s", rec.Code, rec.Body.String())
	}
	if d.loadIntegrationPrefs().RecordActivity {
		t.Fatal("expected RecordActivity persisted as false")
	}

	// POST /api/integrations-toggle returns 202 Accepted for agent toggle (never touches CLAUDE.md).
	req = httptest.NewRequest(http.MethodPost, "/api/integrations-toggle", bytes.NewBufferString(`{"kind":"agent","id":"claude","enable":true}`))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusAccepted {
		t.Fatalf("expected 202 for async agent toggle, got %d: %s", rec.Code, rec.Body.String())
	}
	waitIntegrationJob(t, d, "agent", "claude")
	beforeCleanup, err := os.ReadFile(claudeMD)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(beforeCleanup), "respire:begin") || !strings.Contains(string(beforeCleanup), "# User notes") {
		t.Fatalf("agent toggle unexpectedly modified CLAUDE.md: %q", string(beforeCleanup))
	}

	// POST /api/integrations-cleanup-legacy strips legacy markers while keeping user content.
	req = httptest.NewRequest(http.MethodPost, "/api/integrations-cleanup-legacy", strings.NewReader(`{}`))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("cleanup status=%d body=%s", rec.Code, rec.Body.String())
	}
	cleaned, err := os.ReadFile(claudeMD)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(cleaned), "respire:begin") || !strings.Contains(string(cleaned), "# User notes") {
		t.Fatalf("unexpected cleaned CLAUDE.md: %q", string(cleaned))
	}
	cleaned, err = os.ReadFile(deepseekMD)
	if err != nil {
		t.Fatal(err)
	}
	if strings.TrimSpace(string(cleaned)) != "# User notes" {
		t.Fatalf("unexpected cleaned DeepSeek AGENTS.md: %q", cleaned)
	}
}

func newIntegrationTestDesktop(t *testing.T) (*desktop, string) {
	t.Helper()
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	t.Setenv("LOCALAPPDATA", filepath.Join(home, "AppData", "Local"))
	t.Setenv("APPDATA", filepath.Join(home, "AppData", "Roaming"))
	t.Setenv("RSRS_DATA_DIR", filepath.Join(home, ".rsrs"))
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Root = filepath.Join(home, ".rsrs")
	m.Endpoint = "http://127.0.0.1:0"
	return &desktop{m: m}, home
}

func waitIntegrationJob(t *testing.T, d *desktop, kind, id string) integrationJob {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		job, ok := d.integrations.get(kind, id)
		if ok && job.State != "running" {
			if job.State != "done" || job.Progress != 100 {
				t.Fatalf("unexpected final job: %+v", job)
			}
			return job
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("integration job did not finish")
	return integrationJob{}
}

func integrationTarget(t *testing.T, d *desktop, id string) integrationTargetView {
	t.Helper()
	for _, target := range d.buildIntegrationsState(context.Background())["targets"].([]integrationTargetView) {
		if target.ID == id {
			return target
		}
	}
	t.Fatalf("target %s not found", id)
	return integrationTargetView{}
}

func TestClaudeMCPIntegrationProgressAndState(t *testing.T) {
	d, home := newIntegrationTestDesktop(t)
	configPath := filepath.Join(home, ".claude.json")
	if err := os.WriteFile(configPath, []byte(`{"theme":"dark","mcpServers":{"other":{"command":"other"}}}`), 0600); err != nil {
		t.Fatal(err)
	}
	for _, enable := range []bool{true, false} {
		gate := make(chan struct{})
		job := d.runIntegrationBackground("agent", "claude", "Queued", func(ctx context.Context) (string, error) {
			select {
			case <-gate:
			case <-ctx.Done():
				return "", ctx.Err()
			}
			return d.toggleAgentIntegration(ctx, "claude", enable, false)
		})
		running := integrationTarget(t, d, "claude")
		close(gate)
		if job.State != "running" || running.JobID != job.ID || running.JobState != "running" || !running.Busy {
			t.Fatalf("missing running state: job=%+v target=%+v", job, running)
		}
		waitIntegrationJob(t, d, "agent", "claude")
		target := integrationTarget(t, d, "claude")
		if target.JobState != "done" || target.Progress != 100 || target.Enabled != enable || target.Busy || target.Detail != "~/.claude.json" {
			t.Fatalf("unexpected completed target: %+v", target)
		}
		var cfg struct {
			Theme   string                     `json:"theme"`
			Servers map[string]json.RawMessage `json:"mcpServers"`
		}
		data, err := os.ReadFile(configPath)
		if err != nil {
			t.Fatal(err)
		}
		if err := json.Unmarshal(data, &cfg); err != nil {
			t.Fatal(err)
		}
		_, connected := cfg.Servers["respire"]
		if connected != enable || cfg.Theme != "dark" || cfg.Servers["other"] == nil {
			t.Fatalf("unexpected MCP configuration: %s", data)
		}
	}
}

func TestPluginDisablePersistsOverCachedSource(t *testing.T) {
	d, _ := newIntegrationTestDesktop(t)
	// An auto-managed source remains cached after disabling the integration.
	path := d.pluginPath("respire-dsh")
	if err := os.MkdirAll(filepath.Join(path, ".git"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", t.TempDir())
	if !integrationTarget(t, d, "dsh").Enabled {
		t.Fatal("expected cached source to enable legacy installation")
	}
	d.runIntegrationBackground("agent", "dsh", "Disconnecting", func(ctx context.Context) (string, error) {
		return d.toggleAgentIntegration(ctx, "dsh", false, false)
	})
	waitIntegrationJob(t, d, "agent", "dsh")
	if !pluginSourceExists(path) {
		t.Fatal("auto-managed source should remain cached")
	}
	// A fresh desktop proves the disabled state survives a restart.
	restarted := &desktop{m: d.m}
	prefs := restarted.loadIntegrationPrefs()
	if !prefs.DisabledPlugins["dsh"] || prefs.InstalledPlugins["dsh"] || integrationTarget(t, restarted, "dsh").Enabled {
		t.Fatalf("disabled plugin snapped back to enabled: %+v", prefs)
	}
	// Without a CLI, dsh can reconnect through its supported MCP configuration.
	d.runIntegrationBackground("agent", "dsh", "Connecting", func(ctx context.Context) (string, error) {
		return d.toggleAgentIntegration(ctx, "dsh", true, false)
	})
	waitIntegrationJob(t, d, "agent", "dsh")
	prefs = d.loadIntegrationPrefs()
	if !prefs.InstalledPlugins["dsh"] || prefs.DisabledPlugins["dsh"] || !integrationTarget(t, d, "dsh").Enabled {
		t.Fatalf("reconnect did not clear disabled state: %+v", prefs)
	}
}

func TestIntegrationReplacementCancelsAndJoinsOldJob(t *testing.T) {
	d, _ := newIntegrationTestDesktop(t)
	started, release, canceled := make(chan struct{}), make(chan struct{}), make(chan struct{})
	old := d.runIntegrationBackground("agent", "claude", "Old", func(ctx context.Context) (string, error) {
		close(started)
		<-ctx.Done()
		close(canceled)
		<-release
		if err := d.integrationStep(ctx, "agent", "claude", 90, "Stale"); err == nil {
			return "", errors.New("canceled job published progress")
		}
		return "Old completion", nil
	})
	<-started
	nextStarted := make(chan struct{})
	newJob := d.runIntegrationBackground("agent", "claude", "New", func(ctx context.Context) (string, error) {
		close(nextStarted)
		return "New completion", nil
	})
	<-canceled
	select {
	case <-nextStarted:
		t.Error("replacement ran before previous writer exited")
	default:
	}
	close(release)
	final := waitIntegrationJob(t, d, "agent", "claude")
	if final.ID != newJob.ID || final.ID == old.ID || final.Message != "New completion" {
		t.Fatalf("stale job overwrote replacement: %+v", final)
	}
}

func TestIntegrationPrefsRejectMalformedUpdates(t *testing.T) {
	d, _ := newIntegrationTestDesktop(t)
	if err := os.MkdirAll(d.m.Root, 0700); err != nil {
		t.Fatal(err)
	}
	data := []byte(`{"disabledPlugins":{"dsh":true},`)
	if err := os.WriteFile(d.integrationPrefsPath(), data, 0600); err != nil {
		t.Fatal(err)
	}
	if err := d.setPluginInstalled(context.Background(), "pi", true); err == nil {
		t.Fatal("malformed preferences were overwritten")
	}
	got, err := os.ReadFile(d.integrationPrefsPath())
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(data, got) {
		t.Fatalf("failed update modified preferences: %s", got)
	}
}

func TestCLIIntegrationDisablePersists(t *testing.T) {
	d, _ := newIntegrationTestDesktop(t)
	msg, err := d.toggleCLIIntegration(context.Background(), false)
	if err != nil {
		t.Fatalf("disable cli failed: %v", err)
	}
	if msg != "CLI disconnected" {
		t.Fatalf("unexpected disable msg: %q", msg)
	}
	if !d.loadIntegrationPrefs().CLIDisabled {
		t.Fatal("expected CLIDisabled persisted as true")
	}
	state := d.buildIntegrationsState(context.Background())
	cli, _ := state["cli"].(map[string]any)
	if enabled, _ := cli["enabled"].(bool); enabled {
		t.Fatalf("expected cli.enabled=false after disable, got %+v", cli)
	}
}
