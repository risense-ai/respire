//go:build preview409

package desktop

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
)

// Use a synthetic marker array and a fresh output path outside Git.
func TestPreview409TelemetryCapture(t *testing.T) {
	raw, err := os.ReadFile(os.Getenv("PREVIEW409_MARKERS"))
	if err != nil {
		t.Fatal(err)
	}
	var markers []string
	if err := json.Unmarshal(bytes.TrimPrefix(raw, []byte{0xef, 0xbb, 0xbf}), &markers); err != nil || len(markers) == 0 {
		t.Fatal("invalid synthetic markers", err)
	}
	detail := strings.Join(markers, " ")
	d := newTelemetryDesktop(t)
	var sends atomic.Int32
	captured := make(chan []byte, 1)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if sends.Add(1) != 1 || r.Method != http.MethodPost || r.URL.Path != "/v1/client2/batch" {
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		body, err := io.ReadAll(r.Body)
		if err != nil || !json.Valid(body) {
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		captured <- body
		w.WriteHeader(http.StatusNoContent)
	}))
	defer server.Close()
	d.m.HTTPClient = server.Client()
	t.Setenv("RESPIRE_TELEMETRY_URL", server.URL+"/v1/client2/batch")
	h := &d.telemetry
	observe := func(instance string, count int) {
		h.observeRuntimeHealth(d, map[string]any{"health": map[string]any{
			"instance_id": detail + instance, "http_v1": map[string]any{
				"problem_phases": map[string]any{"store_not_ready": count, detail: 99}, "detail": detail},
		}})
	}
	observe("A", 9)
	observe("A", 10)
	observe("A", 10)
	observe("B", 2)
	observe("A", 20)
	observe("B", 2)
	h.watchSwitch(d, telemetrySwitchReceipt("success"))
	h.observeOperationJSON(d, json.RawMessage(`{"operation_id":"success","kind":"model_switch","state":"completed"}`))
	h.watchSwitch(d, telemetrySwitchReceipt(detail))
	failure, err := json.Marshal(map[string]any{
		"operation_id": detail, "kind": "model_switch", "state": "failed", "message": "timeout " + detail,
		"error": map[string]any{"status": 503, "title": "Unavailable", "code": "store_not_ready", "detail": detail},
	})
	if err != nil {
		t.Fatal(err)
	}
	h.observeOperationJSON(d, failure)
	h.observeOperationJSON(d, failure)
	assertTelemetryOperationActions(t, d, map[string]int{
		"runtime.http_problem.store_not_ready": 3, "model.switch_ok": 1, "model.switch_fail.timeout": 1,
	})
	telemetryFlush(t, d)
	if sends.Load() != 1 {
		t.Fatal("missing enabled POST")
	}
	body := <-captured
	prefs := d.m.Preferences()
	prefs.TelemetryEnabled = false
	if err := d.savePreferences(prefs); err != nil {
		t.Fatal(err)
	}
	observe("B", 5)
	observe("C", 10)
	telemetryFlush(t, d)
	if sends.Load() != 1 {
		t.Fatal("opt-out sent telemetry")
	}
	assertTelemetryOperationActions(t, d, map[string]int{})
	out, err := os.OpenFile(os.Getenv("PREVIEW409_EXPORT"), os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		t.Fatal(err)
	}
	_, err = out.Write(body)
	if closeErr := out.Close(); closeErr != nil {
		t.Fatal(closeErr)
	}
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("markers=%d enabled_posts=1 opted_out_posts=0 bytes=%d", len(markers), len(body))
}
