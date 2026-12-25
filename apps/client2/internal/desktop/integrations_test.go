package desktop

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"respire-client2/internal/host"
)

func TestIntegrationsStateAndLegacyCleanup(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)

	claudeDir := filepath.Join(home, ".claude")
	if err := os.MkdirAll(claudeDir, 0755); err != nil {
		t.Fatal(err)
	}
	claudeMD := filepath.Join(claudeDir, "CLAUDE.md")
	legacy := "# User notes\n\n<!-- respire:begin -->\nold injected prompt\n<!-- respire:end -->\n"
	if err := os.WriteFile(claudeMD, []byte(legacy), 0644); err != nil {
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
	if !stateResp.OK || stateResp.Result.LegacyPrompts.Count != 1 {
		t.Fatalf("expected 1 legacy prompt block, got %+v", stateResp.Result.LegacyPrompts)
	}
	if len(stateResp.Result.Targets) == 0 {
		t.Fatal("expected non-empty targets list")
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
}
