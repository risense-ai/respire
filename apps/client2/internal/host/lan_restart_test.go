package host

import (
	"bytes"
	"context"
	"encoding/json"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func lockLanStartupFixture(root string) (func(), error) {
	if os.Getenv("RESPIRE_TEST_LAN") == "" {
		return func() {}, nil
	}
	path := filepath.Join(root, "fixture-startup-held")
	lock, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err := tryRuntimeLock(lock); err != nil {
		lock.Close()
		return nil, err
	}
	return func() { lock.Close() }, nil
}

// A real child process and loopback listener exercise the host's stop receipt and restart checks.
func lanServingFixture(health HealthInfo) int {
	port := ""
	for i, arg := range os.Args {
		if arg == "--port" && i+1 < len(os.Args) {
			port = os.Args[i+1]
		}
	}
	health.InstanceID, _ = controlUUID()
	health.LanTokenSource = "hash"
	health.LanEnabled = slices.Contains(os.Args, "--allow-lan") && os.Getenv("RESPIRE_TEST_LAN_REJECT") == ""
	health.CredentialState = "required"
	listener, err := net.Listen("tcp", "127.0.0.1:"+port)
	if err != nil {
		return 21
	}
	done := make(chan struct{})
	server := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/health":
			json.NewEncoder(w).Encode(health)
		case "/api/runtime/stop":
			operation, err := controlUUID()
			if err != nil {
				w.WriteHeader(500)
				return
			}
			raw, err := json.Marshal(health)
			if err != nil {
				w.WriteHeader(500)
				return
			}
			var receipt map[string]any
			if json.Unmarshal(raw, &receipt) != nil {
				w.WriteHeader(500)
				return
			}
			receipt["schema_version"], receipt["protocol_version"] = 1, 1
			receipt["operation_id"], receipt["state"], receipt["unfinished"] = operation, "drained", []any{}
			if writeJSON(filepath.Join(health.InstallationRoot, "runtime", "stop-"+health.InstanceID+".json"), receipt) != nil {
				w.WriteHeader(500)
				return
			}
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "state": "accepted", "operation_id": operation})
			close(done)
		default:
			w.WriteHeader(404)
		}
	})}
	go server.Serve(listener)
	<-done
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	if server.Shutdown(ctx) != nil {
		return 22
	}
	return 0
}

func TestLanRestartAndRollbackWithServingChild(t *testing.T) {
	lanTestNoEnv(t)
	for _, reject := range []bool{false, true} {
		t.Run(map[bool]string{false: "restart", true: "rollback"}[reject], func(t *testing.T) {
			m := standaloneTestManager(t)
			info := standaloneTestSelection(t, m)
			listener, err := net.Listen("tcp", "127.0.0.1:0")
			if err != nil {
				t.Fatal(err)
			}
			m.Endpoint = "http://" + listener.Addr().String()
			t.Setenv("RESPIRE_TEST_STARTUP_PORT", strings.TrimPrefix(listener.Addr().String(), "127.0.0.1:"))
			listener.Close()
			t.Setenv("RESPIRE_TEST_STARTUP_CONTROL", "ok")
			t.Setenv("RESPIRE_TEST_LAN", "1")
			if reject {
				t.Setenv("RESPIRE_TEST_LAN_REJECT", "1")
			}
			original := []byte("{\n\t\"allow_lan\":false, \"retained\": 7\n}\n")
			lanTestWrite(t, m, "client.json", string(original))
			lanTestWrite(t, m, "session.json", `{"user":"lan-fixture"}`)
			lanTestWrite(t, m, "agent.json", `{"memory_off":true}`)
			if err := os.MkdirAll(filepath.Join(m.DataRoot, "runtime"), 0700); err != nil {
				t.Fatal(err)
			}
			lanTestWrite(t, m, "runtime/lan_token.hash", "v1:sha256:"+strings.Repeat("a", 32)+":"+strings.Repeat("b", 64))
			ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
			defer cancel()
			before, err := m.startDetached(ctx, info)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() {
				if err := m.Stop(true); err != nil {
					t.Error(err)
				}
			})
			state, err := m.SetAllowLan(ctx, true)
			if reject {
				if err == nil {
					t.Fatal("incorrect Runtime mode accepted")
				}
				raw, readErr := os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
				if readErr != nil || !bytes.Equal(raw, original) {
					t.Fatalf("rollback: %q %v", raw, readErr)
				}
				health, _, healthErr := m.Health(ctx)
				if healthErr != nil || health.LanEnabled || health.InstanceID == before.InstanceID {
					t.Fatalf("prior mode not restored: %+v %v", health, healthErr)
				}
				return
			}
			if err != nil || !state.LanEnabled || !state.Restarted || !state.RuntimeRunning {
				t.Fatalf("enable: %+v %v", state, err)
			}
			lanTestWrite(t, m, "runtime/lan_token.hash", "corrupt")
			state, err = m.SetAllowLan(ctx, false)
			if err != nil || state.LanEnabled || !state.Restarted {
				t.Fatalf("disable: %+v %v", state, err)
			}
		})
	}
}
