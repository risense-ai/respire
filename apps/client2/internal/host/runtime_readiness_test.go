package host

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestRuntimeStatusReadiness(t *testing.T) {
	t.Setenv("RSRS_RPC_TOKEN", "fixture")
	for _, tc := range []struct {
		name, local, migration, sync string
		ready, valid, canSignOut     bool
		owner                        string
	}{
		{"offline", "ready", "none", "unbound", true, true, false, "alpha"},
		{"sync locked", "ready", "none", "locked", true, true, true, "alpha"},
		{"sync unavailable", "ready", "none", "unavailable", true, true, true, "alpha"},
		{"different session", "ready", "none", "locked", true, true, false, "beta"},
		{"legacy locked", "locked", "required", "unavailable", false, true, false, "alpha"},
		{"legacy open", "ready", "required", "unavailable", true, true, false, "alpha"},
		{"unknown destination", "uninitialized", "unknown", "unavailable", false, true, false, "alpha"},
		{"missing", "", "", "", false, false, false, "alpha"},
		{"invalid", "ready", "other", "unbound", false, false, false, "alpha"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			if err := os.WriteFile(filepath.Join(root, "session.json"), []byte(`{"user":"alpha","token":"synthetic"}`), 0600); err != nil {
				t.Fatal(err)
			}
			state := map[string]string{"local": tc.local, "migration": tc.migration, "sync": tc.sync}
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.Header.Get("Authorization") != "Bearer fixture" || r.Method != http.MethodGet {
					t.Error("expected authenticated read")
				}
				w.Header().Set("Content-Type", "application/json")
				switch r.URL.Path {
				case "/v1/health":
					health := map[string]any{"status": "degraded", "instance_id": "test", "capabilities": []string{"readiness.v1"}, "data_dir": root, "store_ready": tc.ready || !tc.valid}
					if tc.local != "" {
						health["account_id"] = controlDigest([]byte(tc.owner))
						health["readiness"] = state
					}
					if tc.ready {
						health["status"] = "ready"
						health["capabilities"] = []string{"readiness.v1", "openapi.v1"}
					}
					_ = json.NewEncoder(w).Encode(health)
				case "/v1/status/light":
					if !tc.ready {
						t.Error("unexpected light status")
					}
					_, _ = w.Write([]byte(`{"space_id":"local","memory_count":3,"local_total":3,"diary_count":0,"indexed_count":0}`))
				default:
					t.Errorf("unexpected request %s", r.URL.Path)
					http.NotFound(w, r)
				}
			}))
			defer server.Close()
			m := &Manager{Endpoint: server.URL, DataRoot: root, localClient: server.Client()}
			raw, err := m.RuntimeStatus(context.Background())
			if err != nil {
				t.Fatal(err)
			}
			var result struct{ Summary map[string]any }
			if err := json.Unmarshal(raw, &result); err != nil {
				t.Fatal(err)
			}
			got, present := result.Summary["readiness"]
			if !present || (got != nil) != tc.valid || result.Summary["unlocked"] != tc.ready {
				t.Fatalf("unexpected status %s", raw)
			}
			if tc.valid {
				for key, value := range state {
					if got.(map[string]any)[key] != value {
						t.Fatalf("unexpected readiness %s", raw)
					}
				}
			}
			if tc.ready && result.Summary["local_alive"] != float64(3) {
				t.Fatalf("missing local count %s", raw)
			}
			if bytes.Contains(raw, []byte("synthetic")) || bytes.Contains(raw, []byte("alpha")) {
				t.Fatal("session details exposed while sync is blocked")
			}
			if result.Summary["session"].(map[string]any)["has_token"] != tc.canSignOut {
				t.Fatal("incorrect sign-out availability")
			}
		})
	}
}
