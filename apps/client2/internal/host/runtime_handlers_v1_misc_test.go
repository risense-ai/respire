package host

import (
	"encoding/json"
	"net/http"
	"sync/atomic"
	"testing"
)

func TestExecuteV1MiscModelProbe(t *testing.T) {
	ctx := t.Context()
	var seenText atomic.Value
	seenText.Store("")
	m := v1TestManager(t, []string{"openapi.v1", "models.v1.active_probe"}, func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != "/v1/models/active/probe" {
			http.NotFound(w, r)
			return
		}
		var body struct {
			Text *string `json:"text"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		if body.Text != nil {
			seenText.Store(*body.Text)
		} else {
			seenText.Store("<nil>")
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"selected":"CPU","backend":"onnx","fallbacks":[],"ready":true,"dimensions":1024,"elapsed_ms":12,"cosine":1,"reference":"CPU","model":"m3"}`))
	})

	raw, handled, err := m.executeV1Operation(ctx, "model_probe", "op-1", json.RawMessage(`{"text":"hello [benchmark 0]"}`))
	if !handled || err != nil {
		t.Fatalf("model_probe with text: handled=%v err=%v", handled, err)
	}
	if got, _ := seenText.Load().(string); got != "hello [benchmark 0]" {
		t.Fatalf("unexpected probe text: %q", got)
	}
	var env struct {
		Command string `json:"command"`
		Status  string `json:"status"`
		Summary struct {
			Selected  string `json:"selected"`
			ElapsedMs int    `json:"elapsed_ms"`
			Model     string `json:"model"`
		} `json:"summary"`
	}
	if err := json.Unmarshal(raw, &env); err != nil || env.Command != "model" || env.Status != "ok" || env.Summary.Selected != "CPU" || env.Summary.ElapsedMs != 12 || env.Summary.Model != "m3" {
		t.Fatalf("unexpected model_probe envelope: %s", raw)
	}

	if _, handled, err := m.executeV1Operation(ctx, "model_probe", "op-2", nil); !handled || err != nil {
		t.Fatalf("model_probe with empty input: handled=%v err=%v", handled, err)
	}
	if got, _ := seenText.Load().(string); got != "<nil>" {
		t.Fatalf("expected omitted text, got %q", got)
	}

	if _, handled, err := m.executeV1Operation(ctx, "model_probe", "op-null", json.RawMessage(`{"text":null}`)); !handled || err == nil {
		t.Fatalf("model_probe with explicit null text should fail: handled=%v err=%v", handled, err)
	}

	mFallback := v1TestManager(t, []string{"openapi.v1"}, func(w http.ResponseWriter, r *http.Request) {
		http.NotFound(w, r)
	})
	if _, handled, err := mFallback.executeV1Operation(ctx, "model_probe", "op-3", nil); handled || err != nil {
		t.Fatalf("missing models.v1.active_probe should fall back, got handled=%v err=%v", handled, err)
	}
}
