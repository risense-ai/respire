package host

import (
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
)

func TestExecuteV1OrganizeClassify(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","organize.v1.classify"]`)
	var mode atomic.Value
	mode.Store("ok")
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/health":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/organize/classify":
			switch mode.Load().(string) {
			case "ok":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"standard","applied":0,"summary":{"total":1},"items":[],"ops":[],"warnings":[]}`))
			case "warn":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[{"id":"a","parent":"b"}],"warnings":["low confidence"]}`))
			case "incomplete":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{}`))
			case "unknown":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"classify_outcome_unknown","title":"Unknown"}`))
			case "truncated":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto"`))
			}
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-1", json.RawMessage(`{"backend":"ds","limit":10}`))
	if !handled || err != nil || !strings.Contains(string(raw), `"status":"ok"`) {
		t.Fatalf("organize_classify ok: handled=%v err=%v raw=%s", handled, err, raw)
	}
	mode.Store("warn")
	rawWarn, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-2", json.RawMessage(`{"auto":true}`))
	if !handled || err != nil || !strings.Contains(string(rawWarn), `"status":"warn"`) {
		t.Fatalf("organize_classify warn: handled=%v err=%v raw=%s", handled, err, rawWarn)
	}
	var unconfirmed *unconfirmedError
	for _, mMode := range []string{"incomplete", "unknown", "truncated"} {
		mode.Store(mMode)
		if _, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-"+mMode, json.RawMessage(`{"auto":true}`)); !handled || !errors.As(err, &unconfirmed) {
			t.Fatalf("organize_classify auto %s must return unconfirmedError: handled=%v err=%v", mMode, handled, err)
		}
	}
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-fb", nil); handled || err != nil {
		t.Fatalf("organize_classify without capability should fall back: handled=%v err=%v", handled, err)
	}
}
