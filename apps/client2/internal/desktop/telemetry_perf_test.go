package desktop

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestPerf365UnavailableTelemetry(t *testing.T) {
	d := newTelemetryDesktop(t)
	var sends atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		sends.Add(1)
		w.WriteHeader(http.StatusNoContent)
	}))
	defer server.Close()
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL+"/batch")
	observe := func(instance string, count int) {
		d.telemetry.observeRuntimeHealth(d, map[string]any{"health": map[string]any{
			"instance_id": instance, "http_v1": map[string]any{"problem_phases": map[string]any{
				"store_not_ready": count, "private-marker": 99}, "detail": "private-marker"},
		}})
	}
	const action = "runtime.http_problem.store_not_ready"
	observe("private-marker-A", 9)
	observe("private-marker-A", 10)
	observe("private-marker-A", 10)
	assertTelemetryOperationActions(t, d, map[string]int{action: 1})
	observe("private-marker-B", 2)
	observe("private-marker-A", 20)
	observe("private-marker-B", 2)
	assertTelemetryOperationActions(t, d, map[string]int{action: 3})
	data, err := json.Marshal(telemetryStored(t, d))
	if err != nil || strings.Contains(string(data), "private-marker") {
		t.Fatal("private runtime fields reached persisted telemetry", err)
	}
	prefs := d.m.Preferences()
	prefs.TelemetryEnabled = false
	if err := d.savePreferences(prefs); err != nil {
		t.Fatal(err)
	}
	observe("private-marker-B", 5)
	observe("private-marker-C", 10)
	if err := d.telemetry.flush(d, context.Background(), time.Second); err != nil {
		t.Fatal(err)
	}
	assertTelemetryOperationActions(t, d, map[string]int{})
	if sends.Load() != 0 {
		t.Fatal("opt-out emitted telemetry")
	}
}
