package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"testing"
)

func TestExecuteV1MemoryOperationsAndFallbacks(t *testing.T) {
	ctx := context.Background()
	dropReq := false
	httpStatus := http.StatusOK
	problemCode := "bad_request"
	overrideBody := ""

	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.URL.Path == "/api/health" {
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
			return
		}
		if r.URL.Path == "/v1/health" {
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":["openapi.v1","memories.v1.extended"]}`))
			return
		}
		if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		if dropReq {
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, hjErr := hj.Hijack(); hjErr == nil {
					_ = conn.Close()
					return
				}
			}
		}
		if httpStatus != http.StatusOK {
			w.WriteHeader(httpStatus)
			_ = json.NewEncoder(w).Encode(map[string]any{"title": "err", "code": problemCode, "status": httpStatus})
			return
		}
		if overrideBody != "" {
			_, _ = w.Write([]byte(overrideBody))
			return
		}
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories":
			var body map[string]any
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body["content"] != "hello" || body["operation_id"] != "op-1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"id":"mem-new","title":"t","content":"hello"}`))
		case r.Method == http.MethodPatch && r.URL.Path == "/v1/memories/mem-1":
			var body map[string]any
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body["title"] != "new-title" || body["operation_id"] != "op-1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"id":"mem-1","title":"new-title","content":"updated"}`))
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories/candidates":
			var body struct {
				Content string `json:"content"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.Content != "draft" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"merge":[{"id":"m-1"}],"parent":[]}`))
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories/recall":
			var body struct {
				Query string `json:"query"`
				TopK  int    `json:"top_k"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.Query != "auth" || body.TopK != 20 {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"hits":[{"id":"m-1","title":"auth"}]}`))
		default:
			http.NotFound(w, r)
		}
	})
	defer closeFn()

	// memory_create happy path
	raw, handled, err := m.executeV1Operation(ctx, "memory_create", "op-1", json.RawMessage(`{"content":"hello","title":"t","tags":"a, b","parent":"p-1","importance":"important"}`))
	if !handled || err != nil {
		t.Fatalf("memory_create: handled=%v err=%v", handled, err)
	}
	var createEnv struct {
		Summary struct {
			ID     string `json:"id"`
			Action string `json:"action"`
		} `json:"summary"`
		Details struct {
			Entry map[string]any `json:"entry"`
		} `json:"details"`
	}
	if err := json.Unmarshal(raw, &createEnv); err != nil || createEnv.Summary.ID != "mem-new" || createEnv.Summary.Action != "created" || createEnv.Details.Entry["id"] != "mem-new" {
		t.Fatalf("unexpected memory_create envelope: %s", raw)
	}

	// memory_update happy path
	raw, handled, err = m.executeV1Operation(ctx, "memory_update", "op-1", json.RawMessage(`{"id":"mem-1","title":"new-title","kind":"self"}`))
	if !handled || err != nil {
		t.Fatalf("memory_update: handled=%v err=%v", handled, err)
	}
	var updateEnv struct {
		Summary struct {
			ID     string `json:"id"`
			Action string `json:"action"`
		} `json:"summary"`
	}
	if err := json.Unmarshal(raw, &updateEnv); err != nil || updateEnv.Summary.ID != "mem-1" || updateEnv.Summary.Action != "updated" {
		t.Fatalf("unexpected memory_update envelope: %s", raw)
	}

	// memory_candidates happy path
	raw, handled, err = m.executeV1Operation(ctx, "memory_candidates", "op-1", json.RawMessage(`{"content":"draft"}`))
	if !handled || err != nil {
		t.Fatalf("memory_candidates: handled=%v err=%v", handled, err)
	}
	var candEnv struct {
		Details struct {
			Merge []map[string]any `json:"merge"`
		} `json:"details"`
	}
	if err := json.Unmarshal(raw, &candEnv); err != nil || len(candEnv.Details.Merge) != 1 {
		t.Fatalf("unexpected memory_candidates envelope: %s", raw)
	}

	// memory_search happy path
	raw, handled, err = m.executeV1Operation(ctx, "memory_search", "op-1", json.RawMessage(`{"query":"auth","limit":20}`))
	if !handled || err != nil {
		t.Fatalf("memory_search: handled=%v err=%v", handled, err)
	}
	var searchEnv struct {
		Summary struct {
			Count int `json:"count"`
		} `json:"summary"`
		Details []map[string]any `json:"details"`
	}
	if err := json.Unmarshal(raw, &searchEnv); err != nil || searchEnv.Summary.Count != 1 || len(searchEnv.Details) != 1 {
		t.Fatalf("unexpected memory_search envelope: %s", raw)
	}

	// Unsupported flags fall back cleanly (handled=false, err=nil)
	for _, tc := range []struct{ name, input string }{
		{"memory_create", `{"content":"x","merge_ids":"a,b"}`},
		{"memory_create", `{"content":"x","force":true}`},
		{"memory_search", `{"query":"x","mode":"fast"}`},
		{"memory_search", `{"query":"x","titles":true}`},
	} {
		if _, handled, err := m.executeV1Operation(ctx, tc.name, "op-1", json.RawMessage(tc.input)); handled || err != nil {
			t.Fatalf("%s(%s) should fall back, got handled=%v err=%v", tc.name, tc.input, handled, err)
		}
	}

	// Empty required fields fail explicitly
	for _, tc := range []struct{ name, input string }{
		{"memory_create", `{"content":"   "}`},
		{"memory_update", `{"id":"   ","title":"t"}`},
		{"memory_candidates", `{"content":""}`},
		{"memory_search", `{"query":" "}`},
	} {
		if _, handled, err := m.executeV1Operation(ctx, tc.name, "op-1", json.RawMessage(tc.input)); !handled || err == nil {
			t.Fatalf("%s(%s) should error, got handled=%v err=%v", tc.name, tc.input, handled, err)
		}
	}

	// Invalid receipts on write wrap unconfirmedError
	var unconf *unconfirmedError
	overrideBody = `{}`
	if _, handled, err := m.executeV1Operation(ctx, "memory_create", "op-1", json.RawMessage(`{"content":"hello"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError for empty create receipt, got handled=%v err=%v", handled, err)
	}
	overrideBody = `{"id":"wrong"}`
	if _, handled, err := m.executeV1Operation(ctx, "memory_update", "op-1", json.RawMessage(`{"id":"mem-1","title":"x"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError for mismatched update receipt, got handled=%v err=%v", handled, err)
	}
	overrideBody = ""

	// Incomplete memory_candidates responses must fail explicitly as ordinary read errors
	for _, badCand := range []string{`{}`, `{"merge":[]}`, `{"merge":null,"parent":[]}`} {
		overrideBody = badCand
		if _, handled, err := m.executeV1Operation(ctx, "memory_candidates", "op-1", json.RawMessage(`{"content":"draft"}`)); !handled || err == nil || errors.As(err, &unconf) {
			t.Fatalf("memory_candidates(%s) should return ordinary error, got handled=%v err=%v", badCand, handled, err)
		}
	}
	overrideBody = ""

	// Explicit 400 rejection on write is not unconfirmedError
	httpStatus = http.StatusBadRequest
	if _, handled, err := m.executeV1Operation(ctx, "memory_create", "op-1", json.RawMessage(`{"content":"hello"}`)); !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected non-unconfirmed error on 400 rejection, got handled=%v err=%v", handled, err)
	}
	httpStatus = http.StatusOK

	// Post-discovery transport failure: write wraps unconfirmedError, read does not
	dropReq = true
	if _, handled, err := m.executeV1Operation(ctx, "memory_update", "op-1", json.RawMessage(`{"id":"mem-1","title":"x"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on write transport drop, got handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "memory_search", "op-1", json.RawMessage(`{"query":"auth"}`)); !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected non-unconfirmed error on read transport drop, got handled=%v err=%v", handled, err)
	}
}
