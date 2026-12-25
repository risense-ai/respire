package desktop

import (
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
)

func (d *desktop) telemetryRoute(w http.ResponseWriter, r *http.Request) bool {
	if r.URL.Path != "/api/telemetry-event" && r.URL.Path != "/api/telemetry-preview" {
		return false
	}
	fail := func(code int, message string) {
		w.WriteHeader(code)
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": message})
	}
	if r.Method == http.MethodGet && r.URL.Path == "/api/telemetry-preview" {
		preview, err := d.telemetry.preview(d)
		if err != nil {
			fail(500, "telemetry preview unavailable")
		} else {
			_ = json.NewEncoder(w).Encode(preview)
		}
		return true
	}
	media, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if r.URL.Path != "/api/telemetry-event" || r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" || err != nil || media != "application/json" {
		fail(403, "telemetry request rejected")
		return true
	}
	var event struct {
		Kind     string `json:"kind"`
		Name     string `json:"name"`
		DwellSec int    `json:"dwellSec"`
		Open     bool   `json:"open"`
	}
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1024))
	decoder.DisallowUnknownFields()
	err = decoder.Decode(&event)
	if err == nil {
		var extra any
		if decoder.Decode(&extra) != io.EOF {
			err = errors.New("trailing JSON")
		}
	}
	if err != nil || event.DwellSec < 0 || (event.Kind != "view" && event.Kind != "action") ||
		(event.Kind == "view" && !telemetryKnownView(event.Name)) ||
		(event.Kind == "action" && (!telemetryFrontendAction.MatchString(event.Name) || !telemetryAction.MatchString(event.Name))) {
		fail(400, "invalid telemetry event")
		return true
	}
	if err := d.telemetry.event(d, event.Kind, event.Name, event.DwellSec, event.Open); err != nil {
		fail(500, "telemetry event unavailable")
		return true
	}
	_ = json.NewEncoder(w).Encode(map[string]any{"ok": true})
	return true
}
