package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"respire-client2/internal/host"
)

func newTelemetryDesktop(t *testing.T) *desktop {
	t.Helper()
	profile := t.TempDir()
	for key, value := range map[string]string{
		"HOME": profile, "USERPROFILE": profile, "RSRS_DATA_DIR": profile,
		"RSRS_RPC_PORT": "15169", "RSRS_RPC_TOKEN": "telemetry-fixture",
		"RSRS_INSTANCE_ID": "telemetry-test",
	} {
		t.Setenv(key, value)
	}
	server := httptest.NewServer(http.NotFoundHandler())
	t.Cleanup(server.Close)
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL+"/batch")
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Endpoint, m.HTTPClient = server.URL, server.Client()
	return &desktop{m: m, closing: make(chan struct{})}
}

func telemetryRequest(t *testing.T, d *desktop, path, body string, want int) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequest(http.MethodPost, path, strings.NewReader(body))
	req.Header.Set("X-Respire-Client", "1")
	req.Header.Set("Content-Type", "application/json")
	res := httptest.NewRecorder()
	d.handler(http.NotFoundHandler()).ServeHTTP(res, req)
	if res.Code != want {
		t.Fatalf("%s status = %d, want %d: %s", path, res.Code, want, res.Body)
	}
	var reply struct {
		OK bool `json:"ok"`
	}
	if err := json.Unmarshal(res.Body.Bytes(), &reply); err != nil || reply.OK != (want == 200) {
		t.Fatalf("unexpected response: %s (decode: %v)", res.Body, err)
	}
	return res
}

func telemetryStored(t *testing.T, d *desktop) telemetryStore {
	t.Helper()
	d.telemetry.mu.Lock()
	defer d.telemetry.mu.Unlock()
	data, err := json.Marshal(d.telemetry.store)
	if err != nil {
		t.Fatal(err)
	}
	var store telemetryStore
	if err := json.Unmarshal(data, &store); err != nil {
		t.Fatal(err)
	}
	return store
}

func telemetryFlush(t *testing.T, d *desktop) {
	t.Helper()
	if err := d.telemetry.flush(d, context.Background(), 5*time.Second); err != nil {
		t.Fatal(err)
	}
}

func TestTelemetryDefaultOnAndViewEvents(t *testing.T) {
	d := newTelemetryDesktop(t)
	if !d.m.Preferences().TelemetryEnabled {
		t.Fatal("new profile must enable telemetry")
	}
	day := telemetryDay(time.Now())
	for _, tc := range []struct {
		dwell int
		open  bool
		want  telemetryView
	}{
		{0, true, telemetryView{Opens: 1}},
		{2, false, telemetryView{Opens: 1, DwellSec: 2}},
		{3, false, telemetryView{Opens: 1, ValidVisits: 1, DwellSec: 5}},
		{999999, true, telemetryView{Opens: 2, ValidVisits: 2, DwellSec: 3605}},
	} {
		body := fmt.Sprintf(`{"kind":"view","name":"models","dwellSec":%d,"open":%t}`, tc.dwell, tc.open)
		telemetryRequest(t, d, "/api/telemetry-event", body, 200)
		store := telemetryStored(t, d)
		for _, buckets := range []map[string]*telemetryBucket{store.Daily, store.Pending} {
			if got := buckets[day].Views["models"]; got == nil || *got != tc.want {
				t.Fatalf("view = %+v, want %+v", got, tc.want)
			}
		}
	}
	data, err := os.ReadFile(telemetryPath(d))
	if err != nil {
		t.Fatal(err)
	}
	var persisted telemetryStore
	if err := json.Unmarshal(data, &persisted); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(persisted, telemetryStored(t, d)) || !telemetryUUID.MatchString(persisted.TelemetryID) {
		t.Fatal("events and random identity must persist")
	}
}

func TestTelemetryRejectsInvalidRequests(t *testing.T) {
	d := newTelemetryDesktop(t)
	valid := `{"kind":"view","name":"models","open":true}`
	for _, tc := range []struct {
		name, body, header, media, method string
		status                            int
	}{
		{"unknown view", `{"kind":"view","name":"private"}`, "1", "application/json", "POST", 400},
		{"backend action", `{"kind":"action","name":"model.switch_ok"}`, "1", "application/json", "POST", 400},
		{"unknown action", `{"kind":"action","name":"feedback.secret"}`, "1", "application/json", "POST", 400},
		{"invalid wizard separator", `{"kind":"action","name":"wizardXcompleted"}`, "1", "application/json", "POST", 400},
		{"invalid feedback separators", `{"kind":"action","name":"feedbackXopenXmanual"}`, "1", "application/json", "POST", 400},
		{"unknown field", `{"kind":"view","name":"models","account":"private"}`, "1", "application/json", "POST", 400},
		{"trailing object", valid + ` {}`, "1", "application/json", "POST", 400},
		{"trailing null", valid + ` null`, "1", "application/json", "POST", 400},
		{"malformed", `{`, "1", "application/json", "POST", 400},
		{"null", `null`, "1", "application/json", "POST", 400},
		{"array", `[]`, "1", "application/json", "POST", 400},
		{"negative dwell", `{"kind":"view","name":"models","dwellSec":-1}`, "1", "application/json", "POST", 400},
		{"fraction dwell", `{"kind":"view","name":"models","dwellSec":3.5}`, "1", "application/json", "POST", 400},
		{"wrong type", `{"kind":"view","name":"models","open":"true"}`, "1", "application/json", "POST", 400},
		{"oversize", strings.Repeat(" ", 1025) + valid, "1", "application/json", "POST", 400},
		{"missing header", valid, "", "application/json", "POST", 403},
		{"wrong header", valid, "0", "application/json", "POST", 403},
		{"wrong media", valid, "1", "text/plain", "POST", 403},
		{"wrong method", valid, "1", "application/json", "GET", 403},
	} {
		t.Run(tc.name, func(t *testing.T) {
			req := httptest.NewRequest(tc.method, "/api/telemetry-event", strings.NewReader(tc.body))
			req.Header.Set("X-Respire-Client", tc.header)
			req.Header.Set("Content-Type", tc.media)
			res := httptest.NewRecorder()
			if !d.telemetryRoute(res, req) || res.Code != tc.status {
				t.Fatalf("status = %d, want %d: %s", res.Code, tc.status, res.Body)
			}
		})
	}
	if store := telemetryStored(t, d); store.TelemetryID != "" || len(store.Daily) != 0 {
		t.Fatalf("rejected requests mutated telemetry: %+v", store)
	}
}

func TestTelemetryConfigDesensitizesSnapshots(t *testing.T) {
	d := newTelemetryDesktop(t)
	h := &d.telemetry
	h.observeState(map[string]any{
		"health": map[string]any{"lan_enabled": true, "account_id": "private-account", "token": "private-token"},
		"engine": map[string]any{"engine": "private-engine", "model_profile": `C:\private\model`, "path": "private-path"},
	})
	h.observeStatus(json.RawMessage(`{"summary":{"autosync":true,"email":"private@example.org"}}`))
	targets := make([]integrationTargetView, 40)
	for i := range targets {
		targets[i] = integrationTargetView{Detected: true, Enabled: i < 2, Path: "private-path", Name: "private-name"}
	}
	h.observeAgents(targets)
	h.mu.Lock()
	got := h.configLocked(host.Preferences{Theme: "private", Language: "private", Layout: "private", CloseBehavior: "private", ProxyMode: "private", ModelMirror: "https://private.example.org/secret"})
	h.mu.Unlock()
	want := telemetryConfig{Theme: "system", Layout: "sidebar", CloseBehavior: "ask", ProxyMode: "system", CustomModelMirror: true, LanEnabled: true, CloudSync: true, ActiveEngine: "other", AgentsDetected: 32, AgentsEnabled: 2}
	if got != want {
		t.Fatalf("sanitized config = %+v, want %+v", got, want)
	}
	data, err := json.Marshal(got)
	if err != nil {
		t.Fatal(err)
	}
	var fields map[string]any
	if err := json.Unmarshal(data, &fields); err != nil {
		t.Fatal(err)
	}
	wantFields := map[string]any{"theme": "system", "language": "", "layout": "sidebar", "closeBehavior": "ask", "proxyMode": "system", "customModelMirror": true, "lanEnabled": true, "cloudSync": true, "activeEngine": "other", "activeModel": "", "agentsDetected": float64(32), "agentsEnabled": float64(2)}
	if !reflect.DeepEqual(fields, wantFields) {
		t.Fatalf("config exposed unexpected fields: %+v", fields)
	}
	h.observeState(map[string]any{"engine": map[string]any{"engine": "cpu", "model_profile": "granite-311m"}})
	h.observeAgents(nil)
	h.mu.Lock()
	got = h.configLocked(host.Preferences{Theme: "dark", Language: "zh", Layout: "compact", CloseBehavior: "tray", ProxyMode: "direct", ModelMirror: "auto"})
	h.mu.Unlock()
	want = telemetryConfig{Theme: "dark", Language: "zh", Layout: "compact", CloseBehavior: "tray", ProxyMode: "direct", CloudSync: true, ActiveEngine: "cpu", ActiveModel: "granite-311m"}
	if got != want {
		t.Fatalf("allowlisted config = %+v, want %+v", got, want)
	}
	h.observeState(nil)
	h.mu.Lock()
	got = h.configLocked(d.m.Preferences())
	h.mu.Unlock()
	if got.ActiveEngine != "" || got.ActiveModel != "" || got.LanEnabled {
		t.Fatalf("missing snapshot must clear cached engine and LAN: %+v", got)
	}
}

func TestTelemetryActionsAndErrorClasses(t *testing.T) {
	d := newTelemetryDesktop(t)
	for _, name := range []string{"wizard.completed", "feedback.open.manual", "wizard.step.model"} {
		body := fmt.Sprintf(`{"kind":"action","name":%q}`, name)
		telemetryRequest(t, d, "/api/telemetry-event", body, 200)
	}
	d.telemetry.action(d, "model.switch_ok")
	d.telemetry.action(d, "model.switch_ok")
	d.integrationAction("claude", true, nil)
	d.integrationAction("private/path@example.org", false, context.DeadlineExceeded)
	d.telemetry.action(d, "private.secret")
	d.telemetry.action(d, "modelXswitch_ok")
	want := map[string]int{"wizard.completed": 1, "feedback.open.manual": 1, "wizard.step.model": 1, "model.switch_ok": 2, "integration.claude.install_ok": 1, "integration.unknown.uninstall_fail.timeout": 1}
	store := telemetryStored(t, d)
	for _, buckets := range []map[string]*telemetryBucket{store.Daily, store.Pending} {
		if got := buckets[telemetryDay(time.Now())].Actions; !reflect.DeepEqual(got, want) {
			t.Fatalf("actions = %+v, want %+v", got, want)
		}
	}
	for _, tc := range []struct {
		err  error
		want string
	}{
		{nil, "other"}, {fmt.Errorf("wrapped: %w", context.Canceled), "canceled"},
		{fmt.Errorf("wrapped: %w", context.DeadlineExceeded), "timeout"},
		{&net.DNSError{IsTimeout: true}, "timeout"}, {&net.DNSError{Err: "offline"}, "network"},
		{errors.New("CLI is not installed on PATH"), "cli_missing"},
		{errors.New("HTTP 403 forbidden"), "auth"}, {errors.New("resource busy"), "conflict"},
		{errors.New("connection refused"), "network"}, {errors.New("private failure detail"), "other"},
	} {
		if got := classifyTelemetryErr(tc.err); got != tc.want {
			t.Errorf("classify(%v) = %q, want %q", tc.err, got, tc.want)
		}
	}
}

func TestTelemetryFlushSendsDeltasIncludingEventsDuringRequest(t *testing.T) {
	d := newTelemetryDesktop(t)
	batches := make(chan telemetryBatch, 3)
	release := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var batch telemetryBatch
		if r.Method != http.MethodPost || r.Header.Get("Content-Type") != "application/json" || json.NewDecoder(r.Body).Decode(&batch) != nil {
			http.Error(w, "invalid batch request", 400)
			return
		}
		batches <- batch
		select {
		case <-release:
			w.WriteHeader(204)
		case <-r.Context().Done():
		}
	}))
	t.Cleanup(server.Close)
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL)
	add := func() {
		t.Helper()
		if err := d.telemetry.event(d, "view", "models", 3, true); err != nil {
			t.Fatal(err)
		}
		d.telemetry.action(d, "model.switch_ok")
	}
	add()
	finished := make(chan error, 1)
	joined := make(chan struct{})
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(func() {
		cancel()
		select {
		case <-joined:
		case <-time.After(6 * time.Second):
			t.Error("telemetry flush goroutine did not stop")
		}
	})
	go func() {
		defer close(joined)
		finished <- d.telemetry.flush(d, ctx, 5*time.Second)
	}()
	var first telemetryBatch
	select {
	case first = <-batches:
	case <-time.After(5 * time.Second):
		t.Fatal("first telemetry POST did not arrive")
	}
	add()
	close(release)
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
	store := telemetryStored(t, d)
	day := telemetryDay(time.Now())
	if got := store.Pending[day]; got == nil || *got.Views["models"] != (telemetryView{Opens: 1, ValidVisits: 1, DwellSec: 3}) || got.Actions["model.switch_ok"] != 1 {
		t.Fatalf("in-flight events lost or double-counted: %+v", got)
	}
	telemetryFlush(t, d)
	second := <-batches
	for i, batch := range []telemetryBatch{first, second} {
		if batch.SchemaVersion != 1 || !telemetryUUID.MatchString(batch.TelemetryID) || batch.ClientVersion == "" || batch.OS == "" || batch.Arch == "" || len(batch.Buckets) != 1 {
			t.Fatalf("batch %d metadata = %+v", i, batch)
		}
		b := batch.Buckets[0]
		if *b.Views["models"] != (telemetryView{Opens: 1, ValidVisits: 1, DwellSec: 3}) || b.Actions["model.switch_ok"] != 1 || (b.Config != nil) != (i == 0) {
			t.Fatalf("batch %d is not its own delta: %+v", i, b)
		}
	}
	store = telemetryStored(t, d)
	if len(store.Pending) != 0 || store.ConfigSentDay != day || store.Daily[day].Actions["model.switch_ok"] != 2 || *store.Daily[day].Views["models"] != (telemetryView{Opens: 2, ValidVisits: 2, DwellSec: 6}) {
		t.Fatalf("incorrect totals after delta delivery: %+v", store)
	}
	telemetryFlush(t, d)
	if len(batches) != 0 {
		t.Fatal("empty flush posted already delivered totals")
	}
}

func TestTelemetryFailedPostRetainsPending(t *testing.T) {
	d := newTelemetryDesktop(t)
	var status atomic.Int32
	status.Store(503)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(int(status.Load())) }))
	t.Cleanup(server.Close)
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL)
	d.telemetry.action(d, "model.download_start")
	before := telemetryStored(t, d)
	if err := d.telemetry.flush(d, context.Background(), 5*time.Second); err == nil {
		t.Fatal("failed POST must return an error")
	}
	if after := telemetryStored(t, d); !reflect.DeepEqual(after, before) {
		t.Fatalf("failed POST changed counters: %+v", after)
	}
	data, err := os.ReadFile(telemetryPath(d))
	if err != nil {
		t.Fatal(err)
	}
	var persisted telemetryStore
	if err := json.Unmarshal(data, &persisted); err != nil || !reflect.DeepEqual(persisted, before) {
		t.Fatalf("pending retry must survive restart: %+v, %v", persisted, err)
	}
	status.Store(204)
	telemetryFlush(t, d)
	if len(telemetryStored(t, d).Pending) != 0 {
		t.Fatal("successful retry did not acknowledge pending delta")
	}
}

type telemetryTestTransport func(*http.Request) (*http.Response, error)

func (fn telemetryTestTransport) RoundTrip(r *http.Request) (*http.Response, error) { return fn(r) }

func TestTelemetryIsolatedShippingRequiresExplicitEndpoint(t *testing.T) {
	d := newTelemetryDesktop(t)
	var unexpected, posts atomic.Int32
	d.m.HTTPClient = &http.Client{Transport: telemetryTestTransport(func(*http.Request) (*http.Response, error) {
		unexpected.Add(1)
		return nil, errors.New("isolated test must never reach default telemetry endpoint")
	})}
	t.Setenv("RESPIRE_TELEMETRY_URL", "")
	d.telemetry.action(d, "model.switch_ok")
	before := telemetryStored(t, d)
	telemetryFlush(t, d)
	if unexpected.Load() != 0 || !reflect.DeepEqual(telemetryStored(t, d), before) {
		t.Fatal("isolated instance shipped without explicit endpoint or consumed pending data")
	}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		posts.Add(1)
		w.WriteHeader(204)
	}))
	t.Cleanup(server.Close)
	d.m.HTTPClient = server.Client()
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL)
	telemetryFlush(t, d)
	if posts.Load() != 1 || len(telemetryStored(t, d).Pending) != 0 {
		t.Fatal("explicit loopback override must permit isolated shipping")
	}
}

func TestTelemetryActionCapDoesNotCreateZeroPendingDelta(t *testing.T) {
	d := newTelemetryDesktop(t)
	d.telemetry.action(d, "model.switch_ok")
	day := telemetryDay(time.Now())
	d.telemetry.mu.Lock()
	d.telemetry.store.Daily[day].Actions["model.switch_ok"] = 100000
	d.telemetry.store.Pending = map[string]*telemetryBucket{}
	d.telemetry.mu.Unlock()
	d.telemetry.action(d, "model.switch_ok")
	store := telemetryStored(t, d)
	if store.Daily[day].Actions["model.switch_ok"] != 100000 || len(store.Pending) != 0 {
		t.Fatalf("capped action generated a phantom pending delta: %+v", store)
	}
}

func TestTelemetryPrunesToFourteenDays(t *testing.T) {
	d := newTelemetryDesktop(t)
	now := time.Date(2026, 12, 25, 12, 0, 0, 0, time.UTC)
	h := &d.telemetry
	h.mu.Lock()
	defer h.mu.Unlock()
	h.store.Daily, h.store.Pending = map[string]*telemetryBucket{}, map[string]*telemetryBucket{}
	for _, buckets := range []map[string]*telemetryBucket{h.store.Daily, h.store.Pending} {
		for offset := -16; offset <= 1; offset++ {
			day := telemetryDay(now.AddDate(0, 0, offset))
			buckets[day] = &telemetryBucket{Config: &telemetryConfig{}, Views: map[string]*telemetryView{"models": {Opens: -1, ValidVisits: 999999, DwellSec: 999999}, "private": {}}, Actions: map[string]int{"model.switch_ok": 200000, "private.secret": 1, "model.zero": 0}}
		}
		buckets["invalid-date"], buckets["2026-12-24"] = &telemetryBucket{}, nil
	}
	h.pruneLocked(now)
	for _, buckets := range []map[string]*telemetryBucket{h.store.Daily, h.store.Pending} {
		if len(buckets) != 13 { // Fourteen days, excluding the deliberately nil bucket.
			t.Fatalf("retained %d buckets, want 13", len(buckets))
		}
		for offset := -13; offset <= 0; offset++ {
			day := telemetryDay(now.AddDate(0, 0, offset))
			if offset == -1 {
				continue
			}
			b := buckets[day]
			if b == nil || b.Day != day || b.Config != nil || len(b.Views) != 1 || *b.Views["models"] != (telemetryView{ValidVisits: 864000, DwellSec: 864000}) || !reflect.DeepEqual(b.Actions, map[string]int{"model.switch_ok": 100000}) {
				t.Fatalf("bad retained bucket for %s: %+v", day, b)
			}
		}
	}
}

func TestTelemetryDisablePurgesFileAndIdentity(t *testing.T) {
	for _, route := range []string{"direct", "save", "import"} {
		t.Run(route, func(t *testing.T) {
			d := newTelemetryDesktop(t)
			d.telemetry.action(d, "model.switch_ok")
			oldID := telemetryStored(t, d).TelemetryID
			if oldID == "" {
				t.Fatal("missing initial identity")
			}
			prefs := d.m.Preferences()
			prefs.TelemetryEnabled = false
			switch route {
			case "direct":
				if err := d.m.SavePreferences(prefs); err != nil {
					t.Fatal(err)
				}
				d.telemetry.disableAndPurge(d)
			case "save":
				telemetryRequest(t, d, "/api/preferences", `{"telemetryEnabled":false}`, 200)
			case "import":
				path := filepath.Join(d.m.Root, "import.json")
				data, err := json.Marshal(prefs)
				if err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(path, data, 0600); err != nil {
					t.Fatal(err)
				}
				body, err := json.Marshal(map[string]string{"path": path})
				if err != nil {
					t.Fatal(err)
				}
				telemetryRequest(t, d, "/api/preferences-import", string(body), 200)
			}
			if d.m.Preferences().TelemetryEnabled {
				t.Fatal("disable did not persist")
			}
			d.telemetry.action(d, "model.switch_ok")
			telemetryFlush(t, d)
			preview, err := d.telemetry.preview(d)
			if err != nil || !reflect.DeepEqual(preview, map[string]any{"enabled": false, "endpoint": telemetryEndpoint(), "payload": nil}) {
				t.Fatalf("disabled preview = %+v, %v", preview, err)
			}
			if _, err := os.Stat(telemetryPath(d)); !errors.Is(err, os.ErrNotExist) {
				t.Fatalf("telemetry file survives disable: %v", err)
			}
			if store := telemetryStored(t, d); store.TelemetryID != "" || len(store.Daily) != 0 || len(store.Pending) != 0 {
				t.Fatalf("disabled identity/counters survive: %+v", store)
			}
			prefs.TelemetryEnabled = true
			if err := d.savePreferences(prefs); err != nil {
				t.Fatal(err)
			}
			d.telemetry.action(d, "model.switch_ok")
			if id := telemetryStored(t, d).TelemetryID; id == oldID || !telemetryUUID.MatchString(id) {
				t.Fatalf("re-enabled telemetry must get a new identity: %q", id)
			}
		})
	}
}

func TestTelemetryPurgeFailureBlocksReenableUntilCleanup(t *testing.T) {
	d := newTelemetryDesktop(t)
	if err := d.telemetry.event(d, "view", "models", 3, true); err != nil {
		t.Fatal(err)
	}
	d.telemetry.action(d, "model.switch_ok")
	oldID := telemetryStored(t, d).TelemetryID
	if !telemetryUUID.MatchString(oldID) {
		t.Fatal("missing initial telemetry UUID")
	}
	path := telemetryPath(d)
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	blocker := filepath.Join(path, "blocker")
	if err := os.WriteFile(blocker, []byte("prevent directory removal"), 0600); err != nil {
		t.Fatal(err)
	}
	assertDisabled := func() {
		t.Helper()
		if d.m.Preferences().TelemetryEnabled {
			t.Fatal("purge failure must keep telemetry disabled in memory")
		}
		data, err := os.ReadFile(filepath.Join(d.m.Root, "preferences.json"))
		if err != nil {
			t.Fatal(err)
		}
		var persisted host.Preferences
		if err := json.Unmarshal(data, &persisted); err != nil || persisted.TelemetryEnabled {
			t.Fatalf("purge failure must keep persisted telemetry disabled: %+v, %v", persisted, err)
		}
		d.telemetry.mu.Lock()
		blocked := d.telemetry.loaded && d.telemetry.loadErr != nil && d.telemetry.initLocked(d) != nil
		d.telemetry.mu.Unlock()
		if !blocked {
			t.Fatal("failed purge must block reloading telemetry state")
		}
		if store := telemetryStored(t, d); store.TelemetryID != "" || len(store.Daily) != 0 || len(store.Pending) != 0 {
			t.Fatalf("failed purge retained old identity or counters: %+v", store)
		}
	}
	prefs := d.m.Preferences()
	prefs.TelemetryEnabled = false
	if err := d.savePreferences(prefs); err == nil {
		t.Fatal("disabling must report the nonempty-directory purge failure")
	}
	assertDisabled()
	prefs.TelemetryEnabled = true
	if err := d.savePreferences(prefs); err == nil {
		t.Fatal("re-enabling must fail while purge remains blocked")
	}
	d.telemetry.action(d, "model.switch_ok")
	assertDisabled()
	if err := os.Remove(blocker); err != nil {
		t.Fatal(err)
	}
	if err := d.savePreferences(prefs); err != nil {
		t.Fatalf("re-enable after removing purge blocker: %v", err)
	}
	if !d.m.Preferences().TelemetryEnabled {
		t.Fatal("successful purge must permit re-enabling")
	}
	if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("re-enabling must finish removing the old store before recording: %v", err)
	}
	d.telemetry.action(d, "model.switch_ok")
	store := telemetryStored(t, d)
	if store.TelemetryID == oldID || !telemetryUUID.MatchString(store.TelemetryID) {
		t.Fatalf("successful cleanup must generate a fresh UUID: %q", store.TelemetryID)
	}
	for _, buckets := range []map[string]*telemetryBucket{store.Daily, store.Pending} {
		b := buckets[telemetryDay(time.Now())]
		if len(buckets) != 1 || b == nil || len(b.Views) != 0 || !reflect.DeepEqual(b.Actions, map[string]int{"model.switch_ok": 1}) {
			t.Fatalf("re-enabled telemetry recovered stale counters: %+v", buckets)
		}
	}
}
