//go:build linux || windows || (darwin && cgo)

package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func remoteTestStore() *hostCredentialStore {
	var mu sync.Mutex
	values := map[string]string{}
	return &hostCredentialStore{
		backends: []string{"test"},
		read: func(_, service, account string) (*string, error) {
			mu.Lock()
			defer mu.Unlock()
			if service != "rsrs" {
				return nil, errors.New("unexpected service")
			}
			value, ok := values[account]
			if !ok {
				return nil, nil
			}
			return &value, nil
		},
		replace: func(service, account string, expected *string, value string) error {
			mu.Lock()
			defer mu.Unlock()
			current, exists := values[account]
			if service != "rsrs" || exists != (expected != nil) || expected != nil && current != *expected {
				return errors.New("credential changed")
			}
			values[account] = value
			return nil
		},
		remove: func(service, account, expected string) error {
			mu.Lock()
			defer mu.Unlock()
			if service != "rsrs" || values[account] != expected {
				return errors.New("credential changed")
			}
			delete(values, account)
			return nil
		},
	}
}

func remoteTestManager(t *testing.T) *Manager {
	m := lanTestManager(t)
	m.Endpoint = "http://127.0.0.1:1"
	m.localEndpoint = m.Endpoint
	m.remoteCredentialStore = remoteTestStore()
	return m
}

func remoteTestHealth(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == "/v1/health" {
		ioJSON, _ := json.Marshal(map[string]any{"status": "ready", "instance_id": "remote-instance", "capabilities": []string{"openapi.v1", "sse.operations.v1"}})
		w.Write(ioJSON)
		return
	}
	w.Write([]byte(`{"server":"respire","v":1,"pid":123,"instance_id":"remote-instance"}`))
}

func TestRemoteURLNormalization(t *testing.T) {
	for raw, want := range map[string]string{"http://192.168.1.2:15169/": "http://192.168.1.2:15169", "HTTPS://Example.COM/": "https://example.com"} {
		got, err := normalizeRemoteURL(raw)
		if err != nil || got != want {
			t.Fatalf("%q: %q %v", raw, got, err)
		}
	}
	for _, raw := range []string{"", "ftp://host", "http:///", "http://u:p@host", "http://host/path", "http://host?", "http://host?q=x", "http://host#", "http://host/#x", "http://host/%2f"} {
		if _, err := normalizeRemoteURL(raw); err == nil {
			t.Fatalf("accepted %q", raw)
		}
	}
}

func TestRemoteScopedIPv6Normalization(t *testing.T) {
	for raw, want := range map[string]string{
		"http://[fe80::1%25eth0]:10215":  "http://[fe80::1%25eth0]:10215",
		"HTTP://[FE80::A%25Eth0]:10215/": "http://[fe80::a%25Eth0]:10215",
	} {
		got, err := normalizeRemoteURL(raw)
		if err != nil || got != want {
			t.Fatalf("%q: got %q, want %q: %v", raw, got, want, err)
		}
		parsed, err := url.Parse(got)
		if err != nil || parsed.String() != want {
			t.Fatalf("normalized origin cannot round-trip: %q: %v", got, err)
		}
	}
}

func TestRemoteScopedIPv6Transport(t *testing.T) {
	m := remoteTestManager(t)
	m.runtimeMode = "remote"
	m.Endpoint = "http://[fe80::a%25Eth0]:10215"
	token := "scoped-token"
	if err := m.replaceRemoteToken(t.Context(), m.Endpoint, nil, &token); err != nil {
		t.Fatal(err)
	}
	var sent bool
	m.localClient.Transport = cliMetadataTransport(func(req *http.Request) (*http.Response, error) {
		sent = true
		if req.URL.Hostname() != "fe80::a%Eth0" || req.Header.Get("Authorization") != "Bearer "+token {
			t.Errorf("invalid scoped request: host=%q authorization=%q", req.URL.Hostname(), req.Header.Get("Authorization"))
		}
		return httptest.NewRecorder().Result(), nil
	})
	req, err := http.NewRequestWithContext(t.Context(), http.MethodGet, m.Endpoint+"/v1/health", nil)
	if err != nil {
		t.Fatal(err)
	}
	response, err := m.runtimeHTTPClient().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if !sent {
		t.Fatal("scoped request did not reach the transport")
	}
}

func TestRemoteSpaceCreateUsesSDKAndReadsCredentialOncePerRequest(t *testing.T) {
	m := remoteTestManager(t)
	var reads, requests atomic.Int32
	read := m.remoteCredentialStore.read
	m.remoteCredentialStore.read = func(backend, service, account string) (*string, error) {
		reads.Add(1)
		return read(backend, service, account)
	}
	var created, activated atomic.Bool
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.Header.Get("Authorization") != "Bearer remote-token" {
			t.Error("remote SDK request is missing its credential")
		}
		switch r.URL.Path {
		case "/api/health", "/v1/health":
			remoteTestHealth(w, r)
		case "/v1/spaces":
			var body runtimesdk.CreateSpaceRequest
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || r.Method != http.MethodPost || body.Name != "new" {
				t.Errorf("invalid space creation: %+v: %v", body, err)
			}
			created.Store(true)
			w.Write([]byte(`{"id":"remote-space","name":"new","role":"owner"}`))
		case "/v1/spaces/remote-space":
			var body runtimesdk.UpdateSpaceRequest
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || r.Method != http.MethodPatch || body.Active == nil || !*body.Active {
				t.Errorf("invalid space activation: %+v: %v", body, err)
			}
			activated.Store(true)
			w.Write([]byte(`{"id":"remote-space","name":"new","role":"owner","active":true}`))
		default:
			t.Errorf("unexpected local custody request: %s", r.URL.Path)
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(server.Close)
	if _, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "remote-token"); err != nil {
		t.Fatal(err)
	}
	reads.Store(0)
	requests.Store(0)
	raw, handled, err := m.executeV1Operation(t.Context(), "space_create", "remote-create", json.RawMessage(`{"name":"new"}`))
	if err != nil || !handled || !created.Load() || !activated.Load() || !json.Valid(raw) {
		t.Fatalf("remote create: handled=%v created=%v activated=%v raw=%s err=%v", handled, created.Load(), activated.Load(), raw, err)
	}
	if reads.Load() != requests.Load() {
		t.Fatalf("credential reads=%d, requests=%d", reads.Load(), requests.Load())
	}
}

func TestRemoteV1RejectsLocalCustody(t *testing.T) {
	m := remoteTestManager(t)
	m.runtimeMode = "remote"
	for _, tc := range []struct{ name, input string }{
		{"space_use", `{"name":"local-space"}`},
		{"space_remove", `{"name":"local-space"}`},
		{"account_use", `{"name":"local-account"}`},
		{"keys_export", `{"out":"keys.json"}`},
		{"space_invite", `{}`},
		{"memory_backup", `{"path":"legacy.db"}`},
		{"memory_import", `{"path":"library.rsrs-backup"}`},
	} {
		_, handled, err := m.executeV1Operation(t.Context(), tc.name, "remote-custody", json.RawMessage(tc.input))
		if !handled || !errors.Is(err, ErrRemoteModeHostActionDisabled) {
			t.Errorf("%s: handled=%v err=%v", tc.name, handled, err)
		}
	}
}

func TestRemoteEndpointBindingAndPersistence(t *testing.T) {
	m := remoteTestManager(t)
	t.Setenv("RSRS_RPC_TOKEN", "local-env-token-must-not-be-used")
	lanTestWrite(t, m, "runtime/token", "local-file-token-must-not-be-used")
	m.localClient.Transport = &http.Transport{Proxy: func(*http.Request) (*url.URL, error) {
		t.Error("Runtime request consulted the proxy")
		return nil, errors.New("proxy must be disabled")
	}}
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		if r.Header.Get("Authorization") != "Bearer endpoint-a" || r.Header.Get("Origin") != "" || r.Header.Get("Cookie") != "" {
			t.Error("incorrect remote headers")
		}
		remoteTestHealth(w, r)
	}))
	defer server.Close()
	ctx := t.Context()
	state, err := m.ConfigureRemote(ctx, "remote", server.URL+"/", "endpoint-a")
	if err != nil || !state.Connected || !state.TokenConfigured {
		t.Fatalf("%+v %v", state, err)
	}
	if _, _, err := m.DashboardHealth(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := m.localRequest(ctx, "POST", "/api/rpc", map[string]string{"method": "status"}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || strings.Contains(string(data), "endpoint-a") {
		t.Fatalf("token persisted: %v", err)
	}
	loaded := &Manager{DataRoot: m.DataRoot, Endpoint: m.localEndpoint}
	if err := loaded.loadRemoteConfig(); err != nil || loaded.ActiveEndpoint() != server.URL {
		t.Fatalf("reload: %v", err)
	}
	before := calls.Load()
	other := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { t.Error("missing token was sent") }))
	defer other.Close()
	state, err = m.ConfigureRemote(ctx, "remote", other.URL, "")
	if err != nil || state.Connected || state.TokenConfigured || calls.Load() != before {
		t.Fatalf("endpoint binding: %+v %v", state, err)
	}
	if err := m.ClearRemoteToken(ctx, other.URL); err != nil {
		t.Fatal(err)
	}
	if value, err := m.readRemoteToken(ctx, server.URL); err != nil || value == nil || *value != "endpoint-a" {
		t.Fatal("clearing B altered A")
	}
	if err := m.ClearRemoteToken(ctx, server.URL); err != nil {
		t.Fatal(err)
	}
	if value, _ := m.readRemoteToken(ctx, server.URL); value != nil {
		t.Fatal("token not cleared")
	}
}

func TestRemoteRefusesRedirectAndSanitizes401(t *testing.T) {
	for _, status := range []int{307, 401} {
		t.Run(http.StatusText(status), func(t *testing.T) {
			m := remoteTestManager(t)
			target := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { t.Error("redirect followed") }))
			defer target.Close()
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Location", target.URL)
				w.WriteHeader(status)
				w.Write([]byte(r.Header.Get("Authorization")))
			}))
			defer server.Close()
			state, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "secret-value")
			if err != nil || state.Connected || !strings.Contains(state.LastError, strconv.Itoa(status)) || strings.Contains(state.LastError, "secret-value") {
				t.Fatalf("%+v %v", state, err)
			}
			_, _, err = m.Health(t.Context())
			if err == nil || !strings.Contains(err.Error(), strconv.Itoa(status)) || strings.Contains(err.Error(), "secret-value") {
				t.Fatalf("%v", err)
			}
		})
	}
}

func TestRemoteFailureNeverFallsBackAndBlocksHostActions(t *testing.T) {
	m := remoteTestManager(t)
	local := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { t.Error("local fallback") }))
	defer local.Close()
	m.Endpoint = local.URL
	m.localEndpoint = local.URL
	state, err := m.ConfigureRemote(t.Context(), "remote", "http://127.0.0.1:1", "remote-token")
	if err != nil || state.Connected {
		t.Fatalf("%+v %v", state, err)
	}
	checks := []func() error{m.Start, func() error { return m.PrepareRuntimeForStartup(t.Context()) }, func() error { return m.Stop(false) }, func() error { return m.InstallRuntime(false, false) }, func() error { _, e := m.SetAllowLan(t.Context(), true); return e }, func() error { _, e := m.ResetLanToken(t.Context()); return e }, func() error { return m.RevokeLanToken(t.Context()) }, func() error { _, e := m.Submit("data_dir_set", "", nil, true, ""); return e }, func() error { _, e := m.StartModelDownload("m3", "quantized", "auto"); return e }, func() error { _, e := m.DeleteModelVariant(t.Context(), "m3", "quantized"); return e }}
	for i, check := range checks {
		if err := check(); !errors.Is(err, ErrRemoteModeHostActionDisabled) {
			t.Fatalf("action %d: %v", i, err)
		}
	}
}

func TestRemoteSwitchCancelsSSEAndTasks(t *testing.T) {
	m := remoteTestManager(t)
	started := make(chan struct{})
	closed := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, "/events") {
			w.Header().Set("Content-Type", "text/event-stream")
			w.WriteHeader(200)
			w.(http.Flusher).Flush()
			close(started)
			<-r.Context().Done()
			close(closed)
			return
		}
		remoteTestHealth(w, r)
	}))
	t.Cleanup(server.Close)
	if _, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "remote-token"); err != nil {
		t.Fatal(err)
	}
	operation, stop := m.runtimeSessionContext()
	defer stop()
	task, cancel := context.WithCancel(t.Context())
	m.taskCancel = cancel
	m.directRuntime = HealthInfo{PID: 123}
	done := make(chan error, 1)
	go func() {
		done <- m.StreamRuntimeOperation(t.Context(), "op", func(runtimesdk.OperationEvent) error { return nil })
	}()
	select {
	case <-started:
	case err := <-done:
		t.Fatalf("stream did not start: %v", err)
	case <-time.After(5 * time.Second):
		t.Fatal("stream timeout")
	}
	if _, err := m.ConfigureRemote(t.Context(), "local", "", ""); err != nil {
		t.Fatal(err)
	}
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("SSE not cancelled")
	}
	select {
	case <-closed:
	case <-time.After(5 * time.Second):
		t.Fatal("server request not cancelled")
	}
	if task.Err() == nil || operation.Err() == nil || m.directRuntime.PID != 0 || m.ActiveEndpoint() != m.localEndpoint {
		t.Fatal("old session retained")
	}
}

func TestRemoteConfigRollbackAndInvalidSavedConfig(t *testing.T) {
	m := remoteTestManager(t)
	lanTestWrite(t, m, "client.json", `{"runtime_mode":"local","unrelated":42}`)
	if err := os.Mkdir(filepath.Join(m.DataRoot, "client.json.lock"), 0700); err != nil {
		t.Fatal(err)
	}
	if _, err := m.ConfigureRemote(t.Context(), "remote", "https://example.com", "new-token"); err == nil {
		t.Fatal("configuration write unexpectedly succeeded")
	}
	if token, err := m.readRemoteToken(t.Context(), "https://example.com"); err != nil || token != nil {
		t.Fatalf("token was not rolled back: %v", err)
	}
	data, err := os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || string(data) != `{"runtime_mode":"local","unrelated":42}` || m.IsRemoteMode() {
		t.Fatalf("failed write changed state: %s %v", data, err)
	}
	if err := os.Remove(filepath.Join(m.DataRoot, "client.json.lock")); err != nil {
		t.Fatal(err)
	}
	if _, err := m.ConfigureRemote(t.Context(), "local", "https://EXAMPLE.com/", ""); err != nil {
		t.Fatal(err)
	}
	data, err = os.ReadFile(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || !strings.Contains(string(data), `"unrelated": 42`) || !strings.Contains(string(data), `"remote_url": "https://example.com"`) {
		t.Fatalf("config fields: %s %v", data, err)
	}
	lanTestWrite(t, m, "client.json", `{"runtime_mode":"remote","remote_url":"http://user@host"}`)
	if err := m.loadRemoteConfig(); err == nil {
		t.Fatal("invalid saved remote config accepted")
	}
}

func TestRemoteTransportRejectsCrossEndpointAndPreservesErrors(t *testing.T) {
	m := remoteTestManager(t)
	target := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		t.Error("cross-endpoint request was sent")
	}))
	defer target.Close()
	client := m.runtimeHTTPClient()
	req, err := http.NewRequestWithContext(t.Context(), "GET", target.URL+"/v1/health", nil)
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Authorization", "Bearer local-only")
	if _, err := client.Do(req); err == nil {
		t.Fatal("cross-endpoint request accepted")
	}

	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/health":
			remoteTestHealth(w, r)
		case "/v1/health":
			w.WriteHeader(404)
		default:
			w.WriteHeader(503)
			w.Write([]byte(`{"code":"sync_outcome_unknown","title":"Unknown outcome","detail":"Query the receipt"}`))
		}
	}))
	defer server.Close()
	if _, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "remote-token"); err != nil {
		t.Fatal(err)
	}
	if _, supported, err := m.runtimeSDK(t.Context(), "openapi.v1"); err != nil || supported {
		t.Fatalf("legacy discovery: %v %v", supported, err)
	}
	req, err = http.NewRequestWithContext(t.Context(), "POST", server.URL+"/v1/sync", nil)
	if err != nil {
		t.Fatal(err)
	}
	_, err = sdkJSON(m.runtimeHTTPClient().Do(req))
	var problem *RuntimeHTTPError
	if !errors.As(err, &problem) || problem.Code != "sync_outcome_unknown" {
		t.Fatalf("lost outcome code: %v", err)
	}
}

func TestRemoteTokenChangesCancelSessionAndRejectStaleHealth(t *testing.T) {
	m := remoteTestManager(t)
	server := httptest.NewServer(http.HandlerFunc(remoteTestHealth))
	defer server.Close()
	if _, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "first-token"); err != nil {
		t.Fatal(err)
	}
	health, _, err := m.Health(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	old, stop := m.runtimeSessionContext()
	defer stop()
	if _, err := m.ConfigureRemote(t.Context(), "remote", server.URL, "second-token"); err != nil {
		t.Fatal(err)
	}
	if old.Err() == nil || m.RemoteState(t.Context(), health, nil).Connected {
		t.Fatal("old token session or health survived replacement")
	}
	active, stopActive := m.runtimeSessionContext()
	defer stopActive()
	if err := m.ClearRemoteToken(t.Context(), server.URL); err != nil {
		t.Fatal(err)
	}
	if active.Err() == nil {
		t.Fatal("clearing token retained the session")
	}
}

func TestRemoteQueuedOperationKeepsItsOriginalSession(t *testing.T) {
	m := remoteTestManager(t)
	ctx, cancel := m.runtimeSessionContext()
	cancel()
	m.jobs = map[string]*Operation{"queued": {ID: "queued", Name: "model_cancel", State: "running"}}
	m.runOperationInSession(ctx, commandSpec{}, nil, "", "queued", "model_cancel", nil)
	if m.jobs["queued"].State != "failed" || !strings.Contains(m.jobs["queued"].Error, "canceled") {
		t.Fatalf("queued operation executed: %+v", m.jobs["queued"])
	}
	m.jobs["queued"] = &Operation{ID: "queued", State: "unconfirmed", Endpoint: "https://other.example"}
	if _, err := m.Recover("queued"); err == nil || !strings.Contains(err.Error(), "different Runtime endpoint") {
		t.Fatalf("cross-endpoint recovery: %v", err)
	}
}
