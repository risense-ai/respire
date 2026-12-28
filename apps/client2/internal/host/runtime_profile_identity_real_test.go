package host

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"testing"
)

func TestRealRuntimeLocalLibraryIdentity(t *testing.T) {
	m, info := realRuntimeManager(t)
	ctx := realRuntimeContext(t)
	t.Cleanup(func() { cleanupRealRuntime(t, m, info) })
	if err := m.PrepareRuntimeForStartup(ctx); err != nil {
		t.Fatal(err)
	}
	token, err := m.runtimeUnlockToken()
	if err != nil {
		t.Fatal(err)
	}
	request := func(method, path string, body any, want int) map[string]any {
		t.Helper()
		raw, err := json.Marshal(body)
		if err != nil {
			t.Fatal(err)
		}
		if body == nil {
			raw = nil
		}
		req, err := http.NewRequestWithContext(ctx, method, m.Endpoint+path, bytes.NewReader(raw))
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Authorization", "Bearer "+token)
		req.Header.Set("Content-Type", "application/json")
		res, err := m.localClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		raw, err = io.ReadAll(io.LimitReader(res.Body, 65536))
		if err != nil || res.StatusCode != want {
			t.Fatalf("%s: HTTP %d, %s, %v", path, res.StatusCode, raw, err)
		}
		var result map[string]any
		if len(raw) > 0 && json.Unmarshal(raw, &result) != nil {
			t.Fatal("invalid owned response")
		}
		return result
	}
	cold := request("GET", "/v1/health", nil, 200)
	request("POST", "/v1/library/create", map[string]any{"instance_id": cold["instance_id"],
		"generation": cold["generation"], "data_dir": cold["data_dir"]}, 201)
	alpha := request("POST", "/v1/spaces", map[string]any{"name": "alpha"}, 201)["id"].(string)
	request("PATCH", "/v1/spaces/"+alpha, map[string]any{"active": true}, 200)
	expected := controlDigest([]byte("local"))
	verify := func() HealthInfo {
		t.Helper()
		root, profile, account, err := m.startupScope(ctx)
		if err != nil || account != expected {
			t.Fatalf("native serving account: %s, %v", account, err)
		}
		health, _, err := m.Health(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if err := m.verifyScopedRuntimeOwner(ctx, health, info, profile, account); err != nil {
			t.Fatal(err)
		}
		if err := m.verifyScopedRuntimeOwner(ctx, health, info, profile, controlDigest([]byte("mallory"))); err == nil {
			t.Fatal("wrong expected serving account accepted")
		}
		image := filepath.Join(m.runtimeDir(info.Version), runtimeBinary())
		if _, err := m.runtimeProfileAccount(ctx, image, controlDigest([]byte("wrong-image")), root, profile); err == nil {
			t.Fatal("wrong image digest accepted")
		}
		endpoint := startupEndpoint{health.PID, health.ProcessStartID, health.ImagePath, health.ImageSHA256,
			health.InstanceID, health.AccountID, health.Generation, m.Endpoint}
		guard, err := m.acquireStartup(ctx, info)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := guard.Finish(&endpoint); err != nil {
			guard.Close()
			t.Fatal(err)
		}
		requireStartupReaped(t, guard)
		m.directRuntime = health
		return health
	}
	verify()
	// No host credential backend is involved: only disposable session hints.
	for _, session := range []string{`{"user":"alice","token":"synthetic"}`, `{"user":"mallory"}`, `{corrupt`} {
		if err := os.WriteFile(filepath.Join(m.DataRoot, "session.json"), []byte(session), 0600); err != nil {
			t.Fatal(err)
		}
		verify()
		request("GET", "/v1/spaces/main/members", nil, 200)
	}
	if err := os.Remove(filepath.Join(m.DataRoot, "session.json")); err != nil {
		t.Fatal(err)
	}
	verify()
	// The production stop/start path must retain its native image/birth/account
	// checks and serve the same child with a new process and instance.
	old := m.directRuntime
	if err := m.stopOwnedDetached(ctx, old); err != nil {
		t.Fatal(err)
	}
	if err := m.PrepareRuntimeForStartup(ctx); err != nil {
		t.Fatal(err)
	}
	fresh := verify()
	if fresh.PID == old.PID || fresh.InstanceID == old.InstanceID {
		t.Fatal("restart reused native owner identity")
	}
	request("GET", "/v1/spaces/"+alpha, nil, 200)
	t.Log("Pinned Runtime identity read, exact-account rejection, image rejection, Held/endpoint completion, local owner stability and production stop/restart verified")
}
