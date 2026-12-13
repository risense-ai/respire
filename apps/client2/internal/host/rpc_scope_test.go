package host

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestRPCBindsOperationsToRuntimeIdentity(t *testing.T) {
	for _, method := range []string{"cli.exec", "model.catalog", "runtime.result"} {
		t.Run(method, func(t *testing.T) {
			called := false
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "application/json")
				if r.URL.Path == "/api/health" {
					_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"account","instance_id":"instance","generation":7}`))
					return
				}
				called = true
				var request struct {
					Scope struct {
						AccountID  string `json:"account_id"`
						InstanceID string `json:"instance_id"`
						Generation uint64 `json:"generation"`
					} `json:"scope"`
					OperationID    string `json:"operation_id"`
					IdempotencyKey string `json:"idempotency_key"`
				}
				if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
					t.Error(err)
				}
				if request.Scope.AccountID != "account" || request.Scope.InstanceID != "instance" || request.Scope.Generation != 7 {
					t.Error("request lost its Runtime identity")
				}
				if method == "cli.exec" {
					if request.OperationID != "original" || request.IdempotencyKey != "original" {
						t.Error("operation identity differs from the original request")
					}
				} else if request.OperationID != "" || request.IdempotencyKey != "" {
					t.Error("catalog or result query must not create an operation")
				}
				_, _ = w.Write([]byte(`{"ok":true}`))
			}))
			defer server.Close()
			manager := &Manager{Endpoint: server.URL, localClient: server.Client()}
			_, err := manager.legacyRPCRequest(context.Background(), map[string]any{"v": 1, "id": "original", "method": method, "args": []string{}})
			if err != nil || !called {
				t.Fatalf("scoped RPC failed: %v", err)
			}
		})
	}
}

func TestRuntimeStatusLockedWarning(t *testing.T) {
	for _, tc := range []struct {
		name      string
		health    func(dataRoot string) map[string]any
		session   string
		wantCred  string
		wantErr   bool
	}{
		{
			name: "keyless degraded warning",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "degraded", "instance_id": "instance", "store_ready": false, "data_dir": dataRoot, "workspace_mode": "normal", "capabilities": []string{}}
			},
			wantCred: "required",
		},
		{
			name: "starting store pending",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "starting", "instance_id": "instance", "store_ready": false, "data_dir": dataRoot, "workspace_mode": "normal", "capabilities": []string{}}
			},
			wantCred: "pending",
		},
		{
			name: "starting store ready pending",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "starting", "instance_id": "instance", "store_ready": true, "data_dir": dataRoot, "workspace_mode": "normal", "capabilities": []string{}}
			},
			wantCred: "pending",
		},
		{
			name: "public only locked health rejected",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "degraded", "instance_id": "instance", "store_ready": false, "capabilities": []string{}}
			},
			wantErr: true,
		},
		{
			name: "missing store_ready",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "ready", "instance_id": "instance", "data_dir": dataRoot, "capabilities": []string{}}
			},
			wantErr: true,
		},
		{
			name: "mismatched data_dir",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "ready", "instance_id": "instance", "store_ready": false, "data_dir": filepath.Join(dataRoot, "other"), "capabilities": []string{}}
			},
			wantErr: true,
		},
		{
			name: "invalid local session",
			health: func(dataRoot string) map[string]any {
				return map[string]any{"status": "ready", "instance_id": "instance", "store_ready": false, "data_dir": dataRoot, "capabilities": []string{}}
			},
			session: `{not-json`,
			wantErr: true,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("RSRS_RPC_TOKEN", "fixture-token")
			dataRoot := t.TempDir()
			if tc.session != "" {
				if err := os.WriteFile(filepath.Join(dataRoot, "session.json"), []byte(tc.session), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path != "/v1/health" {
					http.NotFound(w, r)
					return
				}
				if r.Header.Get("Authorization") != "Bearer fixture-token" {
					http.Error(w, "missing auth", http.StatusUnauthorized)
					return
				}
				w.Header().Set("Content-Type", "application/json")
				_ = json.NewEncoder(w).Encode(tc.health(dataRoot))
			}))
			defer server.Close()
			manager := &Manager{Endpoint: server.URL, DataRoot: dataRoot, localClient: server.Client()}
			envelope, err := manager.RuntimeStatus(context.Background())
			if (err != nil) != tc.wantErr {
				t.Fatalf("status error = %v, want error = %v", err, tc.wantErr)
			}
			if !tc.wantErr {
				var parsed struct {
					Command string `json:"command"`
					Status  string `json:"status"`
					Summary struct {
						CredentialState string `json:"credential_state"`
						StoreReady      bool   `json:"store_ready"`
					} `json:"summary"`
				}
				if err := json.Unmarshal(envelope, &parsed); err != nil || parsed.Command != "status" || parsed.Status != "warn" || parsed.Summary.CredentialState != tc.wantCred {
					t.Fatalf("unexpected locked status: %s (err=%v)", envelope, err)
				}
			}
		})
	}
}

func TestRPCRejectsMissingRuntimeIdentity(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/api/health" {
			t.Error("RPC sent without a complete Runtime identity")
		}
		_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42}`))
	}))
	defer server.Close()
	manager := &Manager{Endpoint: server.URL, localClient: server.Client()}
	if _, err := manager.legacyRPCRequest(context.Background(), map[string]any{"id": "original", "method": "cli.exec"}); err == nil {
		t.Fatal("missing Runtime identity was accepted")
	}
}
