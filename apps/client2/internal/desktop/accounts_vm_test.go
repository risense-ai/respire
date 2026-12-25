package desktop

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"respire-client2/internal/host"
)

func TestAuthStateHubPrunesTerminalOps(t *testing.T) {
	var hub authStateHub
	hub.set("auth_login:a", "desktop-1")
	hub.set("auth_login:b", "desktop-2")
	hub.set("auth_login:c", "desktop-3")
	ops := []host.Operation{
		{ID: "desktop-1", State: "unconfirmed"},
		{ID: "desktop-2", State: "done"},
		{ID: "desktop-3", State: "failed"},
	}
	got := hub.snapshot(ops)
	if len(got) != 1 || got["auth_login:a"] != "desktop-1" {
		t.Fatalf("expected only unconfirmed op kept, got %v", got)
	}
	hub.delete("auth_login:a")
	if len(hub.snapshot(ops)) != 0 {
		t.Fatalf("expected empty after delete")
	}
}

func TestAccountsVMPendingAndSettleRoutes(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "session.json"), []byte(`{"token":"tok-fixture"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(root, "runtime"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "runtime", "token"), []byte("fixture-runtime-token"), 0o600); err != nil {
		t.Fatal(err)
	}
	dataDirJSON, _ := json.Marshal(root)
	var autosync atomic.Bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if strings.HasSuffix(r.URL.Path, "/health") {
			_, _ = w.Write([]byte(`{"server":"respire","status":"ready","v":1,"pid":1,"store_ready":true,"data_dir":` + string(dataDirJSON) + `,"installation_root":` + string(dataDirJSON) + `,"local_total":0,"workspace_mode":"normal","account_id":"acc","instance_id":"inst","generation":1,"capabilities":["openapi.v1"]}`))
			return
		}
		if strings.Contains(r.URL.Path, "sync") {
			auto := "false"
			if autosync.Load() {
				auto = "true"
			}
			_, _ = w.Write([]byte(`{"space_id":"main","state":"idle","pending_outbox":0,"conflicts":0,"remote_alive":0,"remote_configured":true,"autosync":` + auto + `}`))
			return
		}
		if strings.Contains(r.URL.Path, "account") {
			_, _ = w.Write([]byte(`{"signed_in":true,"account_id":"acc","transaction_state":"none"}`))
			return
		}
		if strings.Contains(r.URL.Path, "status") {
			_, _ = w.Write([]byte(`{"space_id":"main","memory_count":0,"local_total":0,"diary_count":0,"indexed_count":0}`))
			return
		}
		http.NotFound(w, r)
	}))
	defer srv.Close()

	t.Setenv("RSRS_DATA_DIR", root)
	t.Setenv("RSRS_RPC_PORT", "15199")
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Endpoint = srv.URL
	d := &desktop{m: m, closing: make(chan struct{})}

	// Reject missing X-Respire-Client header.
	bad := httptest.NewRequest(http.MethodPost, "/api/auth-pending", bytes.NewBufferString(`{"key":"k","requestId":"r"}`))
	badRec := httptest.NewRecorder()
	if !d.accountsVMRoute(badRec, bad) || badRec.Code != http.StatusForbidden {
		t.Fatalf("expected 403 without header, got %d", badRec.Code)
	}

	// Settle session transitions to true when session.json token exists.
	if rawSt, stErr := m.RuntimeStatus(context.Background()); stErr != nil {
		t.Fatalf("RuntimeStatus fixture error: %v (raw=%s)", stErr, rawSt)
	}
	req := httptest.NewRequest(http.MethodPost, "/api/auth-settle", bytes.NewBufferString(`{"kind":"session"}`))
	req.Header.Set("X-Respire-Client", "1")
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	if !d.accountsVMRoute(rec, req) || rec.Code != http.StatusOK {
		t.Fatalf("auth-settle session failed: code=%d body=%s", rec.Code, rec.Body.String())
	}
	var env struct {
		OK     bool `json:"ok"`
		Result struct {
			Settled bool `json:"settled"`
		} `json:"result"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &env); err != nil || !env.OK || !env.Result.Settled {
		t.Fatalf("expected settled=true for session, got %s", rec.Body.String())
	}

	// Settle autosync returns settled=true when runtime autosync matches or is absent.
	autosync.Store(true)
	req2 := httptest.NewRequest(http.MethodPost, "/api/auth-settle", bytes.NewBufferString(`{"kind":"autosync","expectedAutosync":true}`))
	req2.Header.Set("X-Respire-Client", "1")
	req2.Header.Set("Content-Type", "application/json")
	rec2 := httptest.NewRecorder()
	if !d.accountsVMRoute(rec2, req2) || rec2.Code != http.StatusOK {
		t.Fatalf("auth-settle autosync failed: code=%d body=%s", rec2.Code, rec2.Body.String())
	}
	if err := json.Unmarshal(rec2.Body.Bytes(), &env); err != nil || !env.OK || !env.Result.Settled {
		t.Fatalf("expected settled=true for autosync, got %s", rec2.Body.String())
	}
}
