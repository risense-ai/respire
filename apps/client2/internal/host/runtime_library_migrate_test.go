//go:build linux || windows || (darwin && cgo)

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
	"reflect"
	"sync/atomic"
	"testing"
	"time"
)

type migrationTransport struct {
	t    *testing.T
	base http.RoundTripper
}

func (tr migrationTransport) RoundTrip(r *http.Request) (*http.Response, error) {
	if r.URL.Path == "/v1/library/migrate" {
		if _, limited := r.Context().Deadline(); limited {
			tr.t.Error("conversion inherited preparation or HTTP timeout")
		}
	}
	return tr.base.RoundTrip(r)
}

func TestExplicitLibraryMigration(t *testing.T) {
	t.Setenv("RSRS_RPC_TOKEN", "fixture")
	for _, tc := range []struct {
		name                        string
		reads, unlocks, conversions int32
	}{
		{"success", 1, 1, 1}, {"shipped V1 receipt", 1, 1, 1}, {"unlock conflict", 1, 1, 0}, {"wrong key", 1, 1, 1}, {"lost reply", 1, 1, 1},
		{"missing capability", 0, 0, 0}, {"public only", 0, 0, 0}, {"stale", 0, 0, 0}, {"wrong profile", 0, 0, 0},
		{"LAN", 0, 0, 0}, {"ready", 0, 0, 0}, {"missing factor", 1, 0, 0}, {"session changed", 0, 0, 0},
		{"missing ready", 1, 1, 0}, {"ready receipt", 1, 1, 0}, {"wrong schema", 1, 1, 0}, {"null schema", 1, 1, 0}, {"owner replaced", 1, 1, 0},
		{"bad receipt", 1, 1, 1}, {"already pending", 0, 0, 0},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root, err := filepath.EvalSymlinks(t.TempDir())
			if err != nil {
				t.Fatal(err)
			}
			session := []byte(`{"user":"synthetic","vault_version":4,"keyring_backend":"fixture"}`)
			path := filepath.Join(root, "session.json")
			if err := os.WriteFile(path, session, 0600); err != nil {
				t.Fatal(err)
			}
			target := LibraryDestination{InstanceId: "01234567-89ab-4cde-8123-456789abcdef", Generation: 7, DataDir: root}
			owner := HealthInfo{Server: "respire", Protocol: 1, PID: 42, Generation: 7, InstanceID: target.InstanceId, StartupComplete: true,
				InstallationRoot: root, DataDir: root, CredentialState: "required", AccountID: controlDigest([]byte("synthetic")), LanEnabled: tc.name == "LAN"}
			if tc.name == "session changed" {
				owner.AccountID = controlDigest([]byte("another"))
			}
			var reads, unlocks, conversions atomic.Int32
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "application/json")
				send := func(v any) { json.NewEncoder(w).Encode(v) }
				auth := r.Header.Get("Authorization")
				if r.Method == "POST" && auth != "Bearer fixture" {
					t.Error("missing authorization")
				}
				switch r.Method + " " + r.URL.RequestURI() {
				case "GET /api/health":
					current := owner
					if unlocks.Load() > 0 {
						current.CredentialState = "available"
					}
					send(current)
				case "GET /v1/health":
					h := map[string]any{"instance_id": owner.InstanceID, "status": "degraded", "pid": 42, "generation": 7,
						"capabilities": []string{"readiness.v1", "library.migrate.v1", "library.create.v1"}, "store_ready": false}
					if auth == "Bearer fixture" && tc.name != "public only" {
						h["data_dir"], h["account_id"] = root, owner.AccountID
						h["readiness"] = map[string]string{"local": "locked", "migration": "required", "sync": "unavailable"}
					}
					switch tc.name {
					case "missing capability":
						h["capabilities"] = []string{"readiness.v1"}
					case "ready":
						h["store_ready"] = true
					case "owner replaced":
						if unlocks.Load() > 0 {
							h["generation"] = 8
						}
					}
					send(h)
				case "POST /api/runtime/unlock":
					unlocks.Add(1)
					var frame map[string]any
					decodeErr := json.NewDecoder(r.Body).Decode(&frame)
					profile, _ := frame["profile"].(string)
					if decodeErr != nil || len(frame) != 8 || frame["schema_version"] != float64(1) ||
						frame["session_sha256"] != controlDigest(session) || frame["instance_id"] != owner.InstanceID || frame["generation"] != float64(7) ||
						frame["provider_credentials"] != nil || frame["provider_update"] != nil || !samePath(profile, root) {
						t.Error("invalid private session frame")
					}
					switch tc.name {
					case "unlock conflict":
						w.WriteHeader(409)
					case "missing ready":
						send(map[string]any{"schema_version": 1})
					case "ready receipt":
						send(map[string]any{"schema_version": 1, "store_ready": true})
					case "wrong schema":
						send(map[string]any{"schema_version": 2, "store_ready": false})
					case "null schema":
						send(map[string]any{"schema_version": nil, "store_ready": false})
					case "shipped V1 receipt":
						send(map[string]any{"store_ready": false})
					default:
						send(map[string]any{"schema_version": 1, "store_ready": false})
					}
				case "POST /v1/library/migrate":
					conversions.Add(1)
					var body map[string]any
					if unlocks.Load() != 1 || json.NewDecoder(r.Body).Decode(&body) != nil || !reflect.DeepEqual(body, map[string]any{
						"data_dir": root, "instance_id": owner.InstanceID, "generation": float64(7)}) {
						t.Error("unexpected migration payload or order")
					}
					switch tc.name {
					case "wrong key":
						w.WriteHeader(409)
					case "lost reply":
						panic(http.ErrAbortHandler)
					case "bad receipt":
						send(map[string]string{"local": "locked"})
					default:
						send(map[string]string{"local": "ready"})
					}
				default:
					t.Error("unexpected request", r.URL.Path)
				}
			}))
			defer server.Close()
			client := server.Client()
			client.Timeout = 30 * time.Second
			client.Transport = migrationTransport{t, client.Transport}
			m := &Manager{DataRoot: root, Endpoint: server.URL, localClient: client}
			ctx := context.Background()
			if err := m.unlockIfNeededUsing(ctx, owner, func(context.Context, HealthInfo) error {
				t.Fatal("automatic unlock attempted")
				return nil
			}); err != nil {
				t.Fatal(err)
			}
			if tc.name == "stale" {
				target.Generation++
			}
			if tc.name == "wrong profile" {
				target.DataDir = t.TempDir()
			}
			if tc.name == "already pending" {
				m.migrationMu.Lock()
				defer m.migrationMu.Unlock()
			}
			store := hostCredentialStore{backends: []string{"fixture"}, read: func(backend, service, slot string) (*string, error) {
				reads.Add(1)
				if backend != "fixture" || service != "rsrs" || slot != "super:synthetic" {
					t.Fatal("unexpected credential lookup")
				}
				if tc.name == "missing factor" {
					return nil, nil
				}
				value := "synthetic-factor"
				return &value, nil
			}}
			err = m.migrateLocalLibrary(ctx, target, func(ctx context.Context, h HealthInfo) error {
				return m.supplyMigrationSession(ctx, h, store)
			})
			if (err == nil) != (tc.name == "success" || tc.name == "shipped V1 receipt") {
				t.Fatalf("unexpected result %v", err)
			}
			if tc.name == "wrong key" || tc.name == "unlock conflict" {
				var problem *RuntimeHTTPError
				if !errors.As(err, &problem) || problem.Status != 409 {
					t.Fatal("lost conflict status")
				}
			}
			if reads.Load() != tc.reads || unlocks.Load() != tc.unlocks || conversions.Load() != tc.conversions {
				t.Fatalf("reads=%d unlocks=%d conversions=%d err=%v", reads.Load(), unlocks.Load(), conversions.Load(), err)
			}
			if after, err := os.ReadFile(path); err != nil || !bytes.Equal(after, session) {
				t.Fatal("original session changed")
			}
		})
	}
}
