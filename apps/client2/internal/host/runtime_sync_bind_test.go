package host

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestExplicitSyncBinding(t *testing.T) {
	for _, kind := range []string{"fresh", "migrated"} {
		t.Run(kind, func(t *testing.T) { testExplicitSyncBinding(t, kind) })
	}
}

func testExplicitSyncBinding(t *testing.T, kind string) {
	t.Setenv("RSRS_RPC_TOKEN", "fixture")
	root := t.TempDir()
	user := "alpha"
	account := controlDigest([]byte(user))
	caps := []string{"openapi.v1", "readiness.v1", "sync.bind.v1"}
	owner := HealthInfo{Server: "respire", Protocol: 1, PID: 42, InstanceID: "fixture", Generation: 7,
		AccountID: account, DataDir: root, InstallationRoot: root, StoreReady: true, StartupComplete: true}
	if kind == "fresh" {
		owner.AccountID = controlDigest([]byte("local"))
	}
	signedIn := false
	accountUser, transactionState := user, "none"
	accountUnavailable := false
	activeAccount := controlDigest([]byte(root))
	state := "unbound"
	var posts atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		send := func(v any) { json.NewEncoder(w).Encode(v) }
		if r.URL.Path != "/api/health" && r.URL.Path != "/v1/health" && r.Header.Get("Authorization") != "Bearer fixture" {
			t.Error("missing local bearer")
		}
		switch r.Method + " " + r.URL.Path {
		case "GET /api/health":
			send(owner)
		case "GET /v1/health":
			h := map[string]any{"status": "ready", "capabilities": caps, "instance_id": "fixture", "generation": 7, "pid": 42, "store_ready": true}
			if r.Header.Get("Authorization") == "Bearer fixture" {
				h["account_id"], h["data_dir"] = activeAccount, root
				h["readiness"] = map[string]string{"local": "ready", "migration": "none", "sync": state}
			}
			send(h)
		case "GET /v1/status/light":
			send(map[string]any{"space_id": "main", "memory_count": 1, "local_total": 1, "indexed_count": 0, "diary_count": 0})
		case "GET /v1/host/account":
			if accountUnavailable {
				http.Error(w, `{"error":"synthetic unavailable"}`, http.StatusServiceUnavailable)
				return
			}
			send(map[string]any{"signed_in": signedIn, "account_id": accountUser, "transaction_state": transactionState})
		case "POST /v1/sync/trigger":
			var body map[string]string
			if json.NewDecoder(r.Body).Decode(&body) != nil || !reflect.DeepEqual(body, map[string]string{"bind_account_id": account, "space_id": "main"}) {
				t.Errorf("unexpected bind body %v", body)
			}
			posts.Add(1)
			w.WriteHeader(http.StatusAccepted)
			send(map[string]string{"operation_id": "pull-first", "status": "accepted"})
		case "GET /v1/operations/pull-first":
			send(map[string]string{"operation_id": "pull-first", "state": "completed"})
		default:
			t.Error("unexpected request", r.URL.Path)
			http.NotFound(w, r)
		}
	}))
	defer server.Close()
	m := &Manager{Endpoint: server.URL, DataRoot: root, Root: root, localClient: server.Client(), jobs: map[string]*Operation{}}
	ctx := context.Background()
	// An accountless profile must not consult session material.
	sessionPath := filepath.Join(root, "session.json")
	if err := os.Mkdir(sessionPath, 0700); err != nil {
		t.Fatal(err)
	}
	raw, err := m.RuntimeStatus(ctx)
	if err != nil || strings.Contains(string(raw), "sync_binding") || !strings.Contains(string(raw), `"local_alive":1`) {
		t.Fatal("offline local read failed", err)
	}
	session := []byte(`{"user":"alpha","addr":"https://sync.invalid","token":"synthetic"}`)
	if err := os.Remove(sessionPath); err != nil {
		t.Fatal(err)
	}
	activeAccount = owner.AccountID
	signedIn = true
	if err := os.WriteFile(sessionPath, session, 0600); err != nil {
		t.Fatal(err)
	}
	raw, err = m.RuntimeStatus(ctx)
	var snapshot struct {
		Summary struct {
			Target syncBindingTarget `json:"sync_binding"`
		}
	}
	if err != nil || json.Unmarshal(raw, &snapshot) != nil || strings.Contains(string(raw), "synthetic") {
		t.Fatal("invalid status", err)
	}
	target := snapshot.Summary.Target
	if target.User != user || target.Server != "https://sync.invalid" || target.DataDir != root ||
		target.AccountID != owner.AccountID || target.SyncAccountID != account {
		t.Fatal("missing binding review")
	}
	id := "desktop-12345678-1234-4234-8234-123456789abc"
	input, err := json.Marshal(target)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := m.Submit("sync_bind", id, input, false, ""); err == nil {
		t.Fatal("missing confirmation accepted")
	}
	reject := func(candidate syncBindingTarget) {
		t.Helper()
		body, err := json.Marshal(candidate)
		if err != nil {
			t.Fatal(err)
		}
		if _, handled, err := m.executeV1Operation(ctx, "sync_bind", id, body); !handled || err == nil || posts.Load() != 0 {
			t.Fatal("unsafe binding admitted")
		}
	}
	for _, change := range []func(*syncBindingTarget){
		func(c *syncBindingTarget) { c.SpaceID = "beta" },
		func(c *syncBindingTarget) { c.Generation++ },
		func(c *syncBindingTarget) { c.InstanceId = "next" },
		func(c *syncBindingTarget) { c.DataDir = t.TempDir() },
		func(c *syncBindingTarget) { c.AccountID = controlDigest([]byte("beta")) },
		func(c *syncBindingTarget) { c.SyncAccountID = controlDigest([]byte("beta")) },
		func(c *syncBindingTarget) { c.User = "beta" },
		func(c *syncBindingTarget) { c.Server = "https://other.invalid" },
	} {
		candidate := target
		change(&candidate)
		reject(candidate)
	}
	caps = caps[:2]
	reject(target)
	caps = caps[:3]
	signedIn = false
	reject(target)
	signedIn = true
	accountUser = "beta"
	reject(target)
	raw, err = m.RuntimeStatus(ctx)
	if err != nil || strings.Contains(string(raw), "sync_binding") {
		t.Fatal("mismatched cloud session offered binding", err)
	}
	accountUser = user
	transactionState = "login_pending"
	reject(target)
	raw, err = m.RuntimeStatus(ctx)
	if err != nil || strings.Contains(string(raw), "sync_binding") {
		t.Fatal("unfinished login offered binding", err)
	}
	transactionState = "none"
	accountUnavailable = true
	reject(target)
	raw, err = m.RuntimeStatus(ctx)
	if err != nil || strings.Contains(string(raw), "sync_binding\"") ||
		!strings.Contains(string(raw), `"sync_binding_error":true`) || !strings.Contains(string(raw), `"local_alive":1`) ||
		!strings.Contains(string(raw), `"unlocked":true`) {
		t.Fatal("unknown sync authorization suppressed local status", err)
	}
	accountUnavailable = false
	originalOwner := owner.AccountID
	owner.AccountID = controlDigest([]byte("unrelated-library"))
	activeAccount = owner.AccountID
	raw, err = m.RuntimeStatus(ctx)
	if err != nil || strings.Contains(string(raw), "sync_binding") {
		t.Fatal("unrelated library owner offered binding", err)
	}
	owner.AccountID, activeAccount = originalOwner, originalOwner
	owner.LanEnabled = true
	reject(target)
	owner.LanEnabled = false
	state = "ready"
	reject(target)
	state = "unbound"
	t.Setenv("RSRS_RPC_TOKEN", "")
	reject(target)
	t.Setenv("RSRS_RPC_TOKEN", "fixture")
	job, err := m.Submit("sync_bind", id, input, true, "")
	if err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for job.State == "running" && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
		job, err = m.Operation(id)
		if err != nil {
			t.Fatal(err)
		}
	}
	if job.State != "done" || job.RuntimeID != "pull-first" || posts.Load() != 1 {
		t.Fatal(job.State, job.Error, posts.Load())
	}
	if repeated, err := m.Submit("sync_bind", id, input, true, ""); err != nil || repeated.State != "done" || posts.Load() != 1 {
		t.Fatal("duplicate submission did not reuse the original operation")
	}
}
