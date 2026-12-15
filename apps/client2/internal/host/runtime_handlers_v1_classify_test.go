package host

import (
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestExecuteV1OrganizeClassify(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","organize.v1.classify"]`)
	var mode atomic.Value
	mode.Store("ok")
	var lastReqBody atomic.Value
	lastReqBody.Store("")
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/health":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/organize/classify":
			b, _ := io.ReadAll(r.Body)
			lastReqBody.Store(string(b))
			switch mode.Load().(string) {
			case "ok":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"standard","applied":0,"summary":{"total":1},"items":[],"ops":[],"warnings":[]}`))
			case "warn":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[{"id":"a","parent":""}],"warnings":["low confidence"]}`))
			case "incomplete":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{}`))
			case "fail-report":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"standard","applied":0,"summary":{"total":2,"matched":1,"mismatch":0,"unrooted":0,"low_confidence":0,"failed":1},"items":[],"ops":[],"warnings":[],"report":{"command":"classify","status":"fail","summary":{"total":2,"matched":1,"mismatch":0,"unrooted":0,"low_confidence":0,"failed":1},"items":[],"errors":["provider 503"]}}`))
			case "bad-summary":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":0,"summary":null,"items":[],"ops":[],"warnings":[]}`))
			case "wrong-mode":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"standard","applied":0,"summary":{"total":1},"items":[],"ops":[],"warnings":[]}`))
			case "applied-mismatch":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[],"warnings":[]}`))
			case "op-null":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[null],"warnings":[]}`))
			case "op-empty":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[{}],"warnings":[]}`))
			case "op-number":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":1,"summary":{"total":1},"items":[],"ops":[42],"warnings":[]}`))
			case "op-dup":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":2,"summary":{"total":2},"items":[],"ops":[{"id":"a","parent":"b"},{"id":"a","parent":"c"}],"warnings":[]}`))
			case "code-only-problem":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusInternalServerError)
				_, _ = w.Write([]byte(`{"code":"internal_error"}`))
			case "mismatched-status-problem":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","title":"Conflict","status":500,"detail":"Mismatch","code":"library_changed"}`))
			case "trailing-garbage-problem":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","title":"Conflict","status":409,"detail":"Changed","code":"library_changed"}garbage`))
			case "concat-problem":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","title":"Conflict","status":409,"detail":"Changed","code":"library_changed"}{"extra":1}`))
			case "trailing-garbage-200":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto","applied":0,"summary":{},"items":[],"ops":[],"warnings":[]}garbage`))
			case "valid-rejected":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","title":"Conflict","status":409,"detail":"Changed","code":"library_changed"}`))
			case "unknown":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"classify_outcome_unknown","title":"Unknown"}`))
			case "truncated-problem":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":409`))
			case "bad-gateway":
				w.WriteHeader(http.StatusBadGateway)
			case "truncated":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"mode":"auto"`))
			}
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-1", json.RawMessage(`{"backend":"ds","limit":10,"space_id":"space-2"}`))
	if !handled || err != nil || !strings.Contains(string(raw), `"status":"ok"`) {
		t.Fatalf("organize_classify ok: handled=%v err=%v raw=%s", handled, err, raw)
	}
	mode.Store("warn")
	rawWarn, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-2", json.RawMessage(`{"auto":true}`))
	if !handled || err != nil || !strings.Contains(string(rawWarn), `"status":"warn"`) {
		t.Fatalf("organize_classify warn: handled=%v err=%v raw=%s", handled, err, rawWarn)
	}
	mode.Store("fail-report")
	rawFail, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-fail", nil)
	if !handled || err != nil || !strings.Contains(string(rawFail), `"status":"fail"`) || !strings.Contains(string(rawFail), `"provider 503"`) || !strings.Contains(string(rawFail), `"report"`) {
		t.Fatalf("organize_classify fail report must preserve status/errors/report: handled=%v err=%v raw=%s", handled, err, rawFail)
	}
	var unconfirmed *unconfirmedError
	for _, mMode := range []string{"incomplete", "bad-summary", "wrong-mode", "applied-mismatch", "op-null", "op-empty", "op-number", "op-dup", "unknown", "truncated-problem", "code-only-problem", "mismatched-status-problem", "trailing-garbage-problem", "concat-problem", "trailing-garbage-200", "bad-gateway", "truncated"} {
		mode.Store(mMode)
		if _, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-"+mMode, json.RawMessage(`{"auto":true}`)); !handled || !errors.As(err, &unconfirmed) {
			t.Fatalf("organize_classify auto %s must return unconfirmedError: handled=%v err=%v", mMode, handled, err)
		}
	}
	mode.Store("valid-rejected")
	if _, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-valid-rej", json.RawMessage(`{"auto":true}`)); !handled || err == nil || errors.As(err, &unconfirmed) {
		t.Fatalf("organize_classify auto valid-rejected must return ordinary error, got handled=%v err=%v", handled, err)
	}
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "organize_classify", "op-fb", nil); handled || err != nil {
		t.Fatalf("organize_classify without capability should fall back: handled=%v err=%v", handled, err)
	}

	caps.Store(`["openapi.v1","organize.v1.classify"]`)
	mode.Store("ok")
	m.mu.Lock()
	m.Root = t.TempDir()
	m.mu.Unlock()
	op, err := m.Submit("organize_classify", "desktop-11111111-1111-4111-8111-111111111111", json.RawMessage(`{"backend":"ds","limit":10,"space_id":"space-2"}`), true, "")
	if err != nil {
		t.Fatalf("Submit organize_classify with space_id: %v", err)
	}
	deadline := time.Now().Add(2 * time.Second)
	var cur Operation
	for time.Now().Before(deadline) {
		var opErr error
		cur, opErr = m.Operation(op.ID)
		if opErr == nil && cur.State == "done" {
			break
		}
		time.Sleep(10 * time.Millisecond)
	}
	if cur.State != "done" {
		t.Fatalf("Submit organize_classify did not complete: state=%v err=%v", cur.State, cur.Error)
	}
	if !strings.Contains(lastReqBody.Load().(string), `"space_id":"space-2"`) {
		t.Fatalf("expected space_id forwarded via Submit, got %s", lastReqBody.Load().(string))
	}

	caps.Store(`["openapi.v1"]`)
	opFb, err := m.Submit("organize_classify", "desktop-22222222-2222-4222-8222-222222222222", json.RawMessage(`{"backend":"ds","space_id":"space-2"}`), true, "")
	if err != nil {
		t.Fatalf("Submit fallback organize_classify: %v", err)
	}
	deadline = time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		var opErr error
		cur, opErr = m.Operation(opFb.ID)
		if opErr == nil && cur.State == "failed" {
			break
		}
		time.Sleep(10 * time.Millisecond)
	}
	if cur.State != "failed" || !strings.Contains(cur.Error, "space_id") {
		t.Fatalf("fallback organize_classify with space_id must fail explicitly: state=%v err=%v", cur.State, cur.Error)
	}
}
