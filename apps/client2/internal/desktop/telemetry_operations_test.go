package desktop

import (
	"encoding/json"
	"reflect"
	"testing"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
	"respire-client2/internal/host"
)

func telemetrySwitchReceipt(id string) host.ModelSwitchReceipt {
	return host.ModelSwitchReceipt{
		OperationAccepted: &runtimesdk.OperationAccepted{OperationId: id, Status: "accepted"},
		Stream:            true,
	}
}

func TestTelemetryDiscardsInflightConfigFromPreviousScope(t *testing.T) {
	d := newTelemetryDesktop(t)
	state := func(instance string) map[string]any {
		return map[string]any{"connected": true, "health": map[string]any{"instance_id": instance, "account_id": "fixture", "generation": 1}}
	}
	d.telemetry.observeState(state("previous"))
	previous := d.telemetry.scopeToken()
	d.telemetry.observeState(state("current"))
	catalog := json.RawMessage(`{"summary":{"active":{"model":"granite-311m","engine":"cpu"}}}`)
	status := json.RawMessage(`{"summary":{"autosync":true}}`)
	d.telemetry.observeCatalog(catalog, previous)
	d.telemetry.observeStatus(status, previous)
	if got := telemetryObservedConfig(d); got.ActiveModel != "" || got.ActiveEngine != "" || got.CloudSync {
		t.Fatalf("stale response repopulated config: %+v", got)
	}
	current := d.telemetry.scopeToken()
	d.telemetry.observeCatalog(catalog, current)
	d.telemetry.observeStatus(status, current)
	if got := telemetryObservedConfig(d); got.ActiveModel != "granite-311m" || got.ActiveEngine != "cpu" || !got.CloudSync {
		t.Fatalf("current response was discarded: %+v", got)
	}
}

func assertTelemetryOperationActions(t *testing.T, d *desktop, want map[string]int) {
	t.Helper()
	store := telemetryStored(t, d)
	for _, buckets := range []map[string]*telemetryBucket{store.Daily, store.Pending} {
		got := map[string]int{}
		for _, bucket := range buckets {
			for name, count := range bucket.Actions {
				got[name] += count
			}
		}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("operation actions = %+v, want %+v", got, want)
		}
	}
}

func TestTelemetrySwitchAcceptanceDoesNotCountSuccess(t *testing.T) {
	d := newTelemetryDesktop(t)
	h := &d.telemetry
	h.watchSwitch(d, host.ModelSwitchReceipt{})
	h.watchSwitch(d, telemetrySwitchReceipt(""))
	h.watchSwitch(d, telemetrySwitchReceipt("switch-accepted"))
	h.watchSwitch(d, telemetrySwitchReceipt("switch-accepted"))
	for _, state := range []runtimesdk.OperationStatusState{"accepted", "queued", "running"} {
		h.observeOperation(d, runtimesdk.OperationStatus{OperationId: "switch-accepted", Kind: "model_switch", State: state})
	}
	// Neither a different operation kind nor an unregistered ID may consume the receipt.
	h.observeOperation(d, runtimesdk.OperationStatus{OperationId: "switch-accepted", Kind: "model_download", State: "completed"})
	h.observeOperation(d, runtimesdk.OperationStatus{OperationId: "unregistered", Kind: "model_switch", State: "completed"})
	h.observeOperation(d, runtimesdk.OperationStatus{Kind: "model_switch", State: "completed"})
	h.observeOperationJSON(d, json.RawMessage(`{`))
	assertTelemetryOperationActions(t, d, map[string]int{})
	h.observeOperation(d, runtimesdk.OperationStatus{OperationId: "switch-accepted", Kind: "model_switch", State: "completed"})
	assertTelemetryOperationActions(t, d, map[string]int{"model.switch_ok": 1})
}

func TestTelemetrySwitchTerminalOutcomesCountOnceAcrossReplays(t *testing.T) {
	for _, tc := range []struct {
		name, state, detail, action string
	}{
		{"success", "completed", "", "model.switch_ok"},
		{"failure", "failed", "private failure detail", "model.switch_fail.other"},
		{"timeout", "failed", "operation timed out", "model.switch_fail.timeout"},
		{"conflict", "failed", "model busy", "model.switch_fail.conflict"},
		{"cancellation", "cancelled", "", "model.switch_fail.canceled"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := newTelemetryDesktop(t)
			d.telemetry.watchSwitch(d, telemetrySwitchReceipt("terminal-switch"))
			payload := map[string]any{"operation_id": "terminal-switch", "kind": "model_switch", "state": tc.state}
			if tc.detail != "" {
				payload["error"] = map[string]any{"type": "about:blank", "title": "Switch failure", "status": 500, "code": "switch_failed", "detail": tc.detail}
			}
			raw, err := json.Marshal(payload)
			if err != nil {
				t.Fatal(err)
			}
			var operation runtimesdk.OperationStatus
			if err := json.Unmarshal(raw, &operation); err != nil {
				t.Fatal(err)
			}
			// Snapshot and SSE observations can replay the same terminal result.
			d.telemetry.observeOperationJSON(d, raw)
			d.telemetry.observeOperation(d, operation)
			d.telemetry.observeOperationJSON(d, raw)
			for _, state := range []runtimesdk.OperationStatusState{"completed", "failed", "cancelled"} {
				operation.State = state
				d.telemetry.observeOperation(d, operation)
			}
			assertTelemetryOperationActions(t, d, map[string]int{tc.action: 1})
		})
	}
}

func TestTelemetrySwitchPurgeInvalidatesRegisteredOperations(t *testing.T) {
	d := newTelemetryDesktop(t)
	d.telemetry.action(d, "model.download_start")
	oldID := telemetryStored(t, d).TelemetryID
	d.telemetry.watchSwitch(d, telemetrySwitchReceipt("old-switch"))
	d.telemetry.watchSwitch(d, telemetrySwitchReceipt("old-switch-after-enable"))
	prefs := d.m.Preferences()
	prefs.TelemetryEnabled = false
	if err := d.savePreferences(prefs); err != nil {
		t.Fatal(err)
	}
	d.telemetry.watchSwitch(d, telemetrySwitchReceipt("disabled-switch"))
	d.telemetry.observeOperation(d, runtimesdk.OperationStatus{OperationId: "old-switch", Kind: "model_switch", State: "completed"})
	assertTelemetryOperationActions(t, d, map[string]int{})
	prefs.TelemetryEnabled = true
	if err := d.savePreferences(prefs); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"old-switch", "old-switch-after-enable", "disabled-switch"} {
		for _, state := range []runtimesdk.OperationStatusState{"completed", "failed", "cancelled"} {
			d.telemetry.observeOperation(d, runtimesdk.OperationStatus{OperationId: id, Kind: "model_switch", State: state})
		}
	}
	assertTelemetryOperationActions(t, d, map[string]int{})
	d.telemetry.watchSwitch(d, telemetrySwitchReceipt("new-switch"))
	d.telemetry.observeOperation(d, runtimesdk.OperationStatus{OperationId: "new-switch", Kind: "model_switch", State: "completed"})
	assertTelemetryOperationActions(t, d, map[string]int{"model.switch_ok": 1})
	if id := telemetryStored(t, d).TelemetryID; id == oldID || !telemetryUUID.MatchString(id) {
		t.Fatalf("new operation must use a fresh telemetry identity: %q", id)
	}
}

func telemetryObservedConfig(d *desktop) telemetryConfig {
	d.telemetry.mu.Lock()
	defer d.telemetry.mu.Unlock()
	return d.telemetry.configLocked(d.m.Preferences())
}

func TestTelemetryCatalogExplicitNullClearsActiveSelection(t *testing.T) {
	for _, tc := range []struct {
		name, catalog, engine, model string
	}{
		{"details selection", `{"details":{"active":{"model":"granite-311m","engine":"cpu"}}}`, "cpu", "granite-311m"},
		{"summary fallback", `{"summary":{"active":{"model":"granite-311m","engine":"cuda"}}}`, "cuda", "granite-311m"},
		{"details null overrides summary", `{"details":{"active":null},"summary":{"active":{"model":"stale-model","engine":"cpu"}}}`, "", ""},
		{"summary null", `{"summary":{"active":null}}`, "", ""},
		{"missing selection preserves cache", `{"details":{}}`, "metal", "previous-model"},
		{"malformed catalog preserves cache", `{`, "metal", "previous-model"},
		{"invalid selection preserves cache", `{"details":{"active":"private-value"}}`, "metal", "previous-model"},
		{"selection desensitized", `{"details":{"active":{"model":"/private/model","engine":"private-engine"}}}`, "other", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := newTelemetryDesktop(t)
			d.telemetry.observeCatalog(json.RawMessage(`{"details":{"active":{"model":"previous-model","engine":"metal"}}}`))
			d.telemetry.observeCatalog(json.RawMessage(tc.catalog))
			if got := telemetryObservedConfig(d); got.ActiveEngine != tc.engine || got.ActiveModel != tc.model {
				t.Fatalf("catalog selection = %q/%q, want %q/%q", got.ActiveEngine, got.ActiveModel, tc.engine, tc.model)
			}
		})
	}
}

func TestTelemetryConfigScopeChangesInvalidateCachedSelectionAndSync(t *testing.T) {
	for _, tc := range []struct {
		name, account, instance string
		generation              int
	}{
		{"account", "account-b", "instance-a", 1},
		{"instance", "account-a", "instance-b", 1},
		{"generation", "account-a", "instance-a", 2},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := newTelemetryDesktop(t)
			health := map[string]any{"account_id": "account-a", "instance_id": "instance-a", "generation": 1, "lan_enabled": true}
			d.telemetry.observeState(map[string]any{"connected": true, "health": health})
			d.telemetry.observeCatalog(json.RawMessage(`{"details":{"active":{"model":"granite-311m","engine":"cpu"}}}`))
			d.telemetry.observeStatus(json.RawMessage(`{"summary":{"autosync":true}}`))
			// A health-only snapshot in the same scope preserves catalog-derived state.
			d.telemetry.observeState(map[string]any{"connected": true, "health": health})
			if got := telemetryObservedConfig(d); got.ActiveModel != "granite-311m" || got.ActiveEngine != "cpu" || !got.CloudSync || !got.LanEnabled {
				t.Fatalf("same-scope snapshot lost cached config: %+v", got)
			}
			health = map[string]any{"account_id": tc.account, "instance_id": tc.instance, "generation": tc.generation}
			d.telemetry.observeState(map[string]any{"connected": true, "health": health})
			if got := telemetryObservedConfig(d); got.ActiveModel != "" || got.ActiveEngine != "" || got.CloudSync || got.LanEnabled {
				t.Fatalf("new scope retained stale config: %+v", got)
			}
			d.telemetry.observeCatalog(json.RawMessage(`{"summary":{"active":{"model":"new-model","engine":"cuda"}}}`))
			d.telemetry.observeStatus(json.RawMessage(`{"summary":{"autosync":true}}`))
			if got := telemetryObservedConfig(d); got.ActiveModel != "new-model" || got.ActiveEngine != "cuda" || !got.CloudSync {
				t.Fatalf("new scope did not accept fresh config: %+v", got)
			}
			d.telemetry.observeState(map[string]any{"connected": false, "health": health})
			if got := telemetryObservedConfig(d); got.ActiveModel != "" || got.ActiveEngine != "" || got.CloudSync {
				t.Fatalf("disconnected snapshot retained cached config: %+v", got)
			}
		})
	}
}

func TestRuntimeHealthPhaseDeltas(t *testing.T) {
	d := newTelemetryDesktop(t)
	h := &d.telemetry
	observe := func(instance string, queued any, checks int) {
		phases := map[string]any{"queue_timeout": queued, "check_timeout": checks, "unknown": checks, "queue_full": 1.5}
		h.observeRuntimeHealth(d, map[string]any{"health": map[string]any{
			"instance_id": instance, "http_v1": map[string]any{"problem_phases": phases},
		}})
	}
	observe("", 100, 10)
	observe("first", 42.0, 3)
	assertTelemetryOperationActions(t, d, map[string]int{})
	observe("first", 45.0, 5)
	observe("first", 45, 5)
	observe("first", 40, 2)
	observe("first", 46, 6)
	const queue = "runtime.http_problem.queue_timeout"
	const check = "runtime.http_problem.check_timeout"
	assertTelemetryOperationActions(t, d, map[string]int{queue: 4, check: 3})
	h.observeRuntimeHealth(d, map[string]any{"health": json.RawMessage(`{
		"instance_id":"second","http_v1":{"problem_phases":{"queue_timeout":2,"check_timeout":1}}
	}`)})
	assertTelemetryOperationActions(t, d, map[string]int{queue: 6, check: 4})
	observe("first", 47, 7)
	observe("second", 2, 1)
	assertTelemetryOperationActions(t, d, map[string]int{queue: 6, check: 4})
	observe("second", 200000, 1)
	assertTelemetryOperationActions(t, d, map[string]int{queue: 100000, check: 4})
	if err := h.disableAndPurge(d); err != nil {
		t.Fatal(err)
	}
	if h.runtimeInstance != "" || h.runtimePhases != nil || h.runtimeSeen != nil {
		t.Fatal("purge retained runtime counters")
	}
	observe("second", 200010, 2)
	assertTelemetryOperationActions(t, d, map[string]int{})
}
