package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
)

func setupV1TestManager(t *testing.T, handler http.HandlerFunc) (*Manager, func()) {
	t.Helper()
	server := httptest.NewServer(handler)
	dataRoot := t.TempDir()
	runtimeDir := filepath.Join(dataRoot, "runtime")
	if err := os.MkdirAll(runtimeDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(runtimeDir, "token"), []byte("test-bearer-token"), 0o600); err != nil {
		t.Fatal(err)
	}
	m := &Manager{
		DataRoot:    dataRoot,
		Endpoint:    server.URL,
		localClient: server.Client(),
		jobs: map[string]*Operation{
			"op-1": {ID: "op-1", Name: "test"},
		},
	}
	return m, server.Close
}

func TestRPCStatusUsesRuntimeStatusWithoutCLIExec(t *testing.T) {
	var paths []string
	var dataRoot string
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		paths = append(paths, r.Method+" "+r.URL.Path)
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"status":       "ready",
				"instance_id":  "inst",
				"pid":          42,
				"store_ready":  true,
				"data_dir":     dataRoot,
				"capabilities": []string{"openapi.v1"},
			})
		case "/v1/status/light":
			_, _ = w.Write([]byte(`{"space_id":"main","memory_count":10,"diary_count":2,"indexed_count":9,"local_total":12}`))
		case "/v1/sync/status":
			_, _ = w.Write([]byte(`{"space_id":"main","state":"idle","pending_outbox":0,"conflicts":0,"remote_alive":0,"remote_configured":false,"autosync":false}`))
		case "/v1/host/account":
			_, _ = w.Write([]byte(`{"signed_in":false,"transaction_state":"none"}`))
		default:
			http.NotFound(w, r)
		}
	})
	defer closeFn()
	dataRoot = m.DataRoot

	raw, err := m.RPC("status")
	if err != nil {
		t.Fatalf("RPC(status): %v (paths=%v)", err, paths)
	}
	var env map[string]any
	if err := json.Unmarshal(raw, &env); err != nil {
		t.Fatal(err)
	}
	summary := env["summary"].(map[string]any)
	if summary["local_alive"] != float64(10) || summary["space_id"] != "main" {
		t.Fatalf("unexpected RPC(status) summary: %v", summary)
	}
	sawLight := false
	for _, p := range paths {
		if p == "GET /v1/status/light" {
			sawLight = true
		}
		if p == "POST /api/rpc" {
			t.Fatalf("RPC(status) must not call /api/rpc: %v", paths)
		}
	}
	if !sawLight {
		t.Fatalf("expected GET /v1/status/light in %v", paths)
	}
}

func TestExecuteV1Part4aOperations(t *testing.T) {
	ctx := context.Background()
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.URL.Path == "/api/health" {
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
			return
		}
		if r.URL.Path == "/v1/health" {
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":["openapi.v1","diary.fragments.v1","query_log.mark.v1"]}`))
			return
		}
		if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		switch r.URL.Path {
		case "/v1/organize/audit":
			_, _ = w.Write([]byte(`{"issues":0}`))
		case "/v1/organize/resort-status":
			_, _ = w.Write([]byte(`{"counter":3,"limit":10}`))
		case "/v1/diary/search":
			if r.URL.Query().Get("query") != "hello" || r.URL.Query().Get("mode") != "lexical" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"fragments":[{"source_id":"s1","fragment_id":"f1"}]}`))
		case "/v1/diary/fragment":
			if r.URL.Query().Get("source_id") != "s1" || r.URL.Query().Get("fragment_id") != "f1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"text":"entry"}`))
		case "/v1/query-log/mark":
			var body struct {
				Good      bool     `json:"good"`
				Ids       []string `json:"ids"`
				RequestId string   `json:"request_id"`
				Source    string   `json:"source"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || !body.Good || len(body.Ids) != 2 || body.RequestId == "" || body.Source != "human" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"request_id":"` + body.RequestId + `","revision":5}`))
		default:
			http.NotFound(w, r)
		}
	})
	defer closeFn()

	cases := []struct {
		name  string
		input string
	}{
		{"organize_audit", `{}`},
		{"organize_counter", `{}`},
		{"diary_search", `{"query":"hello","limit":5,"mode":"lexical"}`},
		{"diary_fragment", `{"source_id":"s1","fragment_id":"f1","neighbors":2}`},
		{"query_mark", `{"ids":"id-1, id-2","good":true}`},
	}
	for _, tc := range cases {
		raw, handled, err := m.executeV1Operation(ctx, tc.name, "op-1", json.RawMessage(tc.input))
		if !handled || err != nil {
			t.Fatalf("%s: handled=%v err=%v raw=%s", tc.name, handled, err, raw)
		}
	}

	// Ambiguous or empty query_mark must fail explicitly
	for _, bad := range []string{`{"ids":"id-1"}`, `{"ids":"id-1","good":true,"bad":true}`, `{"ids":"","good":true}`} {
		if _, handled, err := m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(bad)); !handled || err == nil {
			t.Fatalf("expected error for query_mark(%s), got handled=%v err=%v", bad, handled, err)
		}
	}
}

func TestExecuteV1Part4aCapabilityFallbackAndHTTPError(t *testing.T) {
	ctx := context.Background()
	caps := `["openapi.v1"]`
	healthStatus := http.StatusOK
	statusCode := http.StatusOK
	problemCode := "bad_request"
	markBody := ""
	dropOp := false
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.URL.Path == "/api/health" {
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
			return
		}
		if r.URL.Path == "/v1/health" {
			if healthStatus != http.StatusOK {
				w.WriteHeader(healthStatus)
				_, _ = w.Write([]byte(`{"title":"err","status":500,"detail":"discovery failed"}`))
				return
			}
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps + `}`))
			return
		}
		if dropOp {
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, hjErr := hj.Hijack(); hjErr == nil {
					_ = conn.Close()
					return
				}
			}
		}
		if statusCode != http.StatusOK {
			w.WriteHeader(statusCode)
			_ = json.NewEncoder(w).Encode(map[string]any{"title": "bad", "code": problemCode, "status": statusCode})
			return
		}
		if r.URL.Path == "/v1/query-log/mark" && markBody != "" {
			if markBody == "ECHO_REV_ZERO" {
				var req struct {
					RequestId string `json:"request_id"`
				}
				_ = json.NewDecoder(r.Body).Decode(&req)
				_ = json.NewEncoder(w).Encode(map[string]any{"request_id": req.RequestId, "revision": 0})
				return
			}
			if markBody == "ECHO_REV_NEG" {
				var req struct {
					RequestId string `json:"request_id"`
				}
				_ = json.NewDecoder(r.Body).Decode(&req)
				_ = json.NewEncoder(w).Encode(map[string]any{"request_id": req.RequestId, "revision": -1})
				return
			}
			_, _ = w.Write([]byte(markBody))
			return
		}
		_, _ = w.Write([]byte(`{}`))
	})
	defer closeFn()

	// Discovery error must propagate without falling back to legacy dispatcher
	healthStatus = http.StatusInternalServerError
	if _, handled, err := m.executeV1Operation(ctx, "diary_search", "op-1", json.RawMessage(`{"query":"x"}`)); handled || err == nil {
		t.Fatalf("expected discovery error without fallback, got handled=%v err=%v", handled, err)
	}
	healthStatus = http.StatusOK

	// Missing diary.fragments.v1 -> handled=false, err=nil
	if _, handled, err := m.executeV1Operation(ctx, "diary_search", "op-1", json.RawMessage(`{"query":"x"}`)); handled || err != nil {
		t.Fatalf("expected fallback on missing capability, got handled=%v err=%v", handled, err)
	}

	// Read-only HTTP 500 on organize_audit must return error without unconfirmedError wrapping
	statusCode = http.StatusInternalServerError
	_, handled, err := m.executeV1Operation(ctx, "organize_audit", "op-1", json.RawMessage(`{}`))
	var unconf *unconfirmedError
	if !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected non-unconfirmed error on read HTTP 500, got handled=%v err=%v", handled, err)
	}

	// query_mark explicit 400 rejection must NOT wrap unconfirmedError
	caps = `["openapi.v1","query_log.mark.v1"]`
	statusCode = http.StatusBadRequest
	problemCode = "invalid_input"
	_, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`))
	if !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected explicit non-unconfirmed error on 400 rejection, got handled=%v err=%v", handled, err)
	}

	// query_mark *_outcome_unknown must wrap unconfirmedError
	statusCode = http.StatusInternalServerError
	problemCode = "write_outcome_unknown"
	_, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`))
	if !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on _outcome_unknown, got handled=%v err=%v", handled, err)
	}

	// query_mark mismatched/empty/negative-revision 200 receipt must wrap unconfirmedError; revision=0 is valid
	statusCode = http.StatusOK
	markBody = `{"request_id":"wrong","revision":1}`
	_, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`))
	if !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on mismatched receipt, got handled=%v err=%v", handled, err)
	}
	markBody = "ECHO_REV_NEG"
	_, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`))
	if !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on negative revision, got handled=%v err=%v", handled, err)
	}
	markBody = "ECHO_REV_ZERO"
	if _, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`)); !handled || err != nil {
		t.Fatalf("expected revision=0 to succeed, got handled=%v err=%v", handled, err)
	}

	// Post-discovery transport failures: write wraps unconfirmedError, read does not
	dropOp = true
	_, handled, err = m.executeV1Operation(ctx, "query_mark", "op-1", json.RawMessage(`{"ids":"a","good":true}`))
	if !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on write transport failure, got handled=%v err=%v", handled, err)
	}
	_, handled, err = m.executeV1Operation(ctx, "organize_audit", "op-1", json.RawMessage(`{}`))
	if !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected non-unconfirmed error on read transport failure, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1Part4bOperationsAndFallbacks(t *testing.T) {
	ctx := context.Background()
	dropDelete := false
	deleteStatus := http.StatusOK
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
		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/v1/diary":
			if r.URL.Query().Get("date") != "2026-12-13" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"entries":[{"id":"d-1","title":"today"}]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/memories/m-1":
			_, _ = w.Write([]byte(`{"id":"m-1","title":"hello"}`))
		case r.Method == http.MethodDelete && r.URL.Path == "/v1/memories/m-1":
			if dropDelete {
				if hj, ok := w.(http.Hijacker); ok {
					if conn, _, hjErr := hj.Hijack(); hjErr == nil {
						_ = conn.Close()
						return
					}
				}
			}
			if deleteStatus != http.StatusOK {
				w.WriteHeader(deleteStatus)
				_ = json.NewEncoder(w).Encode(map[string]any{"title": "not found", "code": "not_found", "status": deleteStatus})
				return
			}
			_, _ = w.Write([]byte(`{"id":"m-1","deleted":true}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/memories/m-1/chain":
			if r.URL.Query().Get("depth") != "3" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"ancestors":[],"entry":{"id":"m-1"},"descendants":[]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/tree":
			if r.URL.Query().Get("from") != "m-1" || r.URL.Query().Get("depth") != "4" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"roots":[{"id":"m-1"}]}`))
		default:
			http.NotFound(w, r)
		}
	})
	defer closeFn()

	// diary_list single-day (from == to) maps to ?date=... and puts entries array in details
	raw, handled, err := m.executeV1Operation(ctx, "diary_list", "op-1", json.RawMessage(`{"from":"2026-12-13","to":"2026-12-13"}`))
	if !handled || err != nil {
		t.Fatalf("diary_list: handled=%v err=%v", handled, err)
	}
	var diaryEnv struct {
		Details []map[string]any `json:"details"`
	}
	if err := json.Unmarshal(raw, &diaryEnv); err != nil || len(diaryEnv.Details) != 1 || diaryEnv.Details[0]["id"] != "d-1" {
		t.Fatalf("unexpected diary_list envelope: %s", raw)
	}

	// diary_list empty, whitespace, multi-day range, or contains filter falls back cleanly (handled=false, err=nil)
	for _, fallbackInput := range []string{`{}`, `{"date":"   "}`, `{"from":"   ","to":"   "}`, `{"from":"2026-12-01","to":"2026-12-31"}`, `{"date":"2026-12-13","contains":"foo"}`} {
		if _, handled, err := m.executeV1Operation(ctx, "diary_list", "op-1", json.RawMessage(fallbackInput)); handled || err != nil {
			t.Fatalf("diary_list(%s) should fall back, got handled=%v err=%v", fallbackInput, handled, err)
		}
	}

	// organize_suggestions falls back cleanly due to legacy frontend orphan/target schema
	if _, handled, err := m.executeV1Operation(ctx, "organize_suggestions", "op-1", json.RawMessage(`{"top":50}`)); handled || err != nil {
		t.Fatalf("organize_suggestions should fall back, got handled=%v err=%v", handled, err)
	}

	// memory_show wraps details.entry
	raw, handled, err = m.executeV1Operation(ctx, "memory_show", "op-1", json.RawMessage(`{"id":"m-1"}`))
	if !handled || err != nil {
		t.Fatalf("memory_show: handled=%v err=%v", handled, err)
	}
	var showEnv struct {
		Details struct {
			Entry map[string]any `json:"entry"`
		} `json:"details"`
	}
	if err := json.Unmarshal(raw, &showEnv); err != nil || showEnv.Details.Entry["id"] != "m-1" {
		t.Fatalf("unexpected memory_show envelope: %s", raw)
	}

	// memory_chain (depth 1..3) and unsupported depth fallback (0, 4..8), plus memory_tree (non-outline)
	if _, handled, err := m.executeV1Operation(ctx, "memory_chain", "op-1", json.RawMessage(`{"id":"m-1","depth":3}`)); !handled || err != nil {
		t.Fatalf("memory_chain: handled=%v err=%v", handled, err)
	}
	for _, outOfRange := range []string{`{"id":"m-1","depth":0}`, `{"id":"m-1","depth":4}`} {
		if _, handled, err := m.executeV1Operation(ctx, "memory_chain", "op-1", json.RawMessage(outOfRange)); handled || err != nil {
			t.Fatalf("memory_chain(%s) should fall back, got handled=%v err=%v", outOfRange, handled, err)
		}
	}
	if _, handled, err := m.executeV1Operation(ctx, "memory_tree", "op-1", json.RawMessage(`{"from":"m-1","depth":4}`)); !handled || err != nil {
		t.Fatalf("memory_tree: handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "memory_tree", "op-1", json.RawMessage(`{"outline":true}`)); handled || err != nil {
		t.Fatalf("memory_tree(outline=true) should fall back, got handled=%v err=%v", handled, err)
	}

	// Empty id rejected explicitly
	for _, op := range []string{"memory_show", "memory_delete", "memory_chain"} {
		if _, handled, err := m.executeV1Operation(ctx, op, "op-1", json.RawMessage(`{"id":""}`)); !handled || err == nil {
			t.Fatalf("%s with empty id should error, got handled=%v err=%v", op, handled, err)
		}
	}

	// memory_delete success, explicit 404 (not unconfirmed), and transport drop (unconfirmedError)
	if _, handled, err := m.executeV1Operation(ctx, "memory_delete", "op-1", json.RawMessage(`{"id":"m-1"}`)); !handled || err != nil {
		t.Fatalf("memory_delete: handled=%v err=%v", handled, err)
	}
	var unconf *unconfirmedError
	deleteStatus = http.StatusNotFound
	if _, handled, err := m.executeV1Operation(ctx, "memory_delete", "op-1", json.RawMessage(`{"id":"m-1"}`)); !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("memory_delete 404 should not be unconfirmedError, got handled=%v err=%v", handled, err)
	}
	deleteStatus = http.StatusOK
	dropDelete = true
	if _, handled, err := m.executeV1Operation(ctx, "memory_delete", "op-1", json.RawMessage(`{"id":"m-1"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("memory_delete transport drop should be unconfirmedError, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1MemoryLifecycleOperations(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","memories.v1.lifecycle"]`)
	var dropWrite atomic.Bool
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if r.URL.Path == "/api/health" {
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
			return
		}
		if r.URL.Path == "/v1/health" {
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
			return
		}
		if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		if dropWrite.Load() && r.Method == http.MethodPost {
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, hjErr := hj.Hijack(); hjErr == nil {
					_ = conn.Close()
					return
				}
			}
		}
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories/m-1/restore":
			_, _ = w.Write([]byte(`{"id":"m-1","restored":true}`))
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories/m-1/purge":
			_, _ = w.Write([]byte(`{"id":"m-1","purged":true}`))
		case r.Method == http.MethodPost && r.URL.Path == "/v1/memories/m-1/promote":
			_, _ = w.Write([]byte(`{"id":"m-1","new_parent":"m-root","changed":true}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	for _, tc := range []struct {
		op, want string
	}{
		{"memory_restore", `"restored":true`},
		{"memory_purge", `"purged":true`},
		{"memory_promote", `"new_parent":"m-root"`},
	} {
		raw, handled, err := m.executeV1Operation(ctx, tc.op, "op-1", json.RawMessage(`{"id":"m-1"}`))
		if !handled || err != nil || !strings.Contains(string(raw), tc.want) {
			t.Fatalf("%s: handled=%v err=%v raw=%s", tc.op, handled, err, raw)
		}
	}

	// Transport drop on write wraps unconfirmedError
	var unconf *unconfirmedError
	dropWrite.Store(true)
	if _, handled, err := m.executeV1Operation(ctx, "memory_purge", "op-1", json.RawMessage(`{"id":"m-1"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on transport drop, got handled=%v err=%v", handled, err)
	}
	dropWrite.Store(false)

	// Missing memories.v1.lifecycle falls back cleanly to legacy CLI
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "memory_restore", "op-1", json.RawMessage(`{"id":"m-1"}`)); handled || err != nil {
		t.Fatalf("missing capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1DiagnosticsOperations(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","diagnostics.v1"]`)
	var legacyCalled atomic.Bool
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/memory-revision":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"profile":"/tmp/respire","revision":"rev-42"}`))
		case "/v1/doctor":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			remote := r.URL.Query().Get("remote")
			_, _ = w.Write([]byte(`{"command":"doctor","status":"ok","summary":{"remote":"` + remote + `"},"items":[],"actions":[],"errors":[],"details":{}}`))
		case "/api/rpc":
			legacyCalled.Store(true)
			_, _ = w.Write([]byte(`{"command":"doctor","status":"ok","summary":{"legacy":true},"items":[]}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	revRaw, handled, err := m.executeV1Operation(ctx, "memory_revision", "op-1", nil)
	if !handled || err != nil || !strings.Contains(string(revRaw), `"revision":"rev-42"`) {
		t.Fatalf("memory_revision: handled=%v err=%v raw=%s", handled, err, revRaw)
	}

	docRaw, handled, err := m.executeV1Operation(ctx, "doctor", "op-1", json.RawMessage(`{"remote":true}`))
	if !handled || err != nil || !strings.Contains(string(docRaw), `"remote":"true"`) {
		t.Fatalf("doctor execute: handled=%v err=%v raw=%s", handled, err, docRaw)
	}

	rpcRaw, err := m.RPC("doctor")
	if err != nil || !strings.Contains(string(rpcRaw), `"command":"doctor"`) || legacyCalled.Load() {
		t.Fatalf("RPC(doctor) with diagnostics.v1: err=%v legacy=%v raw=%s", err, legacyCalled.Load(), rpcRaw)
	}

	// Missing diagnostics.v1 falls back cleanly to legacy CLI / RPC
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "memory_revision", "op-2", nil); handled || err != nil {
		t.Fatalf("missing capability should fall back for memory_revision, got handled=%v err=%v", handled, err)
	}
	if _, err := m.RPC("doctor"); err != nil || !legacyCalled.Load() {
		t.Fatalf("RPC(doctor) without diagnostics.v1 should fall back to /api/rpc, got err=%v legacy=%v", err, legacyCalled.Load())
	}
}

func TestExecuteV1AgentConfig(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","agent_config.v1"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/agent-config":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"workspace_mode":"normal","diary_mode":"concise"}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	// agent_config wraps response under summary
	if raw, handled, err := m.executeV1Operation(ctx, "agent_config", "op-1", nil); !handled || err != nil || !strings.Contains(string(raw), `"workspace_mode":"normal"`) {
		t.Fatalf("agent_config: handled=%v err=%v raw=%s", handled, err, raw)
	}

	// Missing capability falls back cleanly to legacy CLI
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "agent_config", "op-2", nil); handled || err != nil {
		t.Fatalf("agent_config without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1Materials(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","materials.v1"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/materials/book":
			if r.URL.Query().Get("root") != "note-1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"root":{"id":"note-1","title":"Root"},"chapters":[],"total_entries":0,"total_chars":0}`))
		case "/v1/materials/portrait":
			if r.URL.Query().Get("limit") != "40" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"preferences":[],"decisions":[],"emotions":[],"skills":[],"top_themes":[],"timeline":[],"total_entries":0}`))
		case "/v1/materials/tree":
			if r.URL.Query().Get("root") != "note-1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"node":"note-1","count":1,"material":"# rsrs subtree material\n"}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	if raw, handled, err := m.executeV1Operation(ctx, "book_material", "op-1", json.RawMessage(`{"root":"note-1"}`)); !handled || err != nil || !strings.Contains(string(raw), `"total_chars":0`) {
		t.Fatalf("book_material: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if raw, handled, err := m.executeV1Operation(ctx, "portrait_material", "op-2", json.RawMessage(`{"limit":40}`)); !handled || err != nil || !strings.Contains(string(raw), `"preferences":[]`) {
		t.Fatalf("portrait_material: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if raw, handled, err := m.executeV1Operation(ctx, "portrait_material", "op-2b", nil); !handled || err != nil || !strings.Contains(string(raw), `"preferences":[]`) {
		t.Fatalf("portrait_material default limit=40: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if _, handled, err := m.executeV1Operation(ctx, "portrait_material", "op-2c", json.RawMessage(`{"limit":0}`)); handled || err != nil {
		t.Fatalf("portrait_material limit=0 should fall back, got handled=%v err=%v", handled, err)
	}
	if raw, handled, err := m.executeV1Operation(ctx, "memory_material", "op-3", json.RawMessage(`{"root":"note-1"}`)); !handled || err != nil || !strings.Contains(string(raw), `"material":"# rsrs subtree material`) {
		t.Fatalf("memory_material: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if _, handled, err := m.executeV1Operation(ctx, "memory_material", "op-4", json.RawMessage(`{}`)); handled || err != nil {
		t.Fatalf("memory_material without root should fall back, got handled=%v err=%v", handled, err)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "book_material", "op-5", json.RawMessage(`{"root":"note-1"}`)); handled || err != nil {
		t.Fatalf("book_material without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1OrganizeAnalysis(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","organize.v1.analysis"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/organize/duplicates":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"total":2,"roots":1,"orphans":1,"max_depth":1,"clusters":[],"settled":0}`))
		case "/v1/organize/tree-cure":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"roots":[],"lone_roots":0,"suggests":[]}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	if raw, handled, err := m.executeV1Operation(ctx, "organize_duplicates", "op-1", json.RawMessage(`{"min":0.8,"top":30}`)); !handled || err != nil || !strings.Contains(string(raw), `"clusters":[]`) {
		t.Fatalf("organize_duplicates: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if raw, handled, err := m.executeV1Operation(ctx, "organize_suggestions", "op-2", json.RawMessage(`{"top":50}`)); !handled || err != nil || !strings.Contains(string(raw), `"suggests":[]`) {
		t.Fatalf("organize_suggestions: handled=%v err=%v raw=%s", handled, err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	for _, op := range []string{"organize_duplicates", "organize_suggestions"} {
		if _, handled, err := m.executeV1Operation(ctx, op, "op-3", json.RawMessage(`{"top":10}`)); handled || err != nil {
			t.Fatalf("%s without capability should fall back, got handled=%v err=%v", op, handled, err)
		}
	}
}

func TestExecuteV1OrganizeResort(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","organize.v1.resort"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/organize/resort/preview":
			_, _ = w.Write([]byte(`{"moved":1,"applied":false,"items":[{"id":"n2","short_id":"n2","parent_short_id":"n1","title":"Child"}]}`))
		case "/v1/organize/resort/apply":
			_, _ = w.Write([]byte(`{"moved":1,"applied":true,"counter":"reset","items":[{"id":"n2","short_id":"n2","parent_short_id":"n1","title":"Child"}]}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	if raw, handled, err := m.executeV1Operation(ctx, "organize_resort_preview", "op-1", json.RawMessage(`{"spec":"{\"ops\":[{\"id\":\"n2\",\"parent\":\"n1\"}]}"}`)); !handled || err != nil || !strings.Contains(string(raw), `"applied":false`) {
		t.Fatalf("organize_resort_preview: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if raw, handled, err := m.executeV1Operation(ctx, "organize_resort_apply", "op-2", json.RawMessage(`{"spec":{"ops":[{"id":"n2","parent":"n1"}]}}`)); !handled || err != nil || !strings.Contains(string(raw), `"counter":"reset"`) {
		t.Fatalf("organize_resort_apply: handled=%v err=%v raw=%s", handled, err, raw)
	}
	if _, handled, err := m.executeV1Operation(ctx, "organize_resort_apply", "op-3", json.RawMessage(`{"spec":{"ops":[{"id":"n2","parent":""}]}}`)); handled || err != nil {
		t.Fatalf("organize_resort_apply empty parent should fall back, got handled=%v err=%v", handled, err)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "organize_resort_preview", "op-4", json.RawMessage(`{"spec":{"ops":[{"id":"n2","parent":"n1"}]}}`)); handled || err != nil {
		t.Fatalf("organize_resort_preview without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1MemoryShare(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","memories.v1.share"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/memories/share":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" || r.URL.Query().Get("root") != "n1" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"root":"Share Root","count":2,"chars":42,"prompt_chars":80,"prompt":"Share prompt","payload":"encoded-payload"}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	if raw, handled, err := m.executeV1Operation(ctx, "memory_share", "op-1", json.RawMessage(`{"root":"n1"}`)); !handled || err != nil || !strings.Contains(string(raw), `"payload":"encoded-payload"`) {
		t.Fatalf("memory_share: handled=%v err=%v raw=%s", handled, err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "memory_share", "op-2", json.RawMessage(`{"root":"n1"}`)); handled || err != nil {
		t.Fatalf("memory_share without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1OrganizePlan(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","organize.v1.plan"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/organize/classify/plan":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"mode":"preview","dry_run":false,"ops":[],"warnings":[],"applied":0,"summary":{"total":2,"pool_total":2,"trivial_skipped":0,"proposed":0,"dry_run":true}}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	if raw, handled, err := m.executeV1Operation(ctx, "organize_plan", "op-1", nil); !handled || err != nil || !strings.Contains(string(raw), `"ops":[]`) {
		t.Fatalf("organize_plan: handled=%v err=%v raw=%s", handled, err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "organize_plan", "op-2", nil); handled || err != nil {
		t.Fatalf("organize_plan without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1SessionImportTargets(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","sessions.v1.import_targets"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/sessions/import/targets":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"count":1,"installed":1,"targets":[{"id":"codex","name":"Codex","installed":true,"roots":["/mock/.codex/sessions"]}]}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "session_import_targets", "op-1", nil)
	if !handled || err != nil {
		t.Fatalf("session_import_targets: handled=%v err=%v raw=%s", handled, err, raw)
	}
	var env struct {
		Summary map[string]int `json:"summary"`
		Details []struct {
			ID string `json:"id"`
		} `json:"details"`
	}
	if err := json.Unmarshal(raw, &env); err != nil || len(env.Details) != 1 || env.Details[0].ID != "codex" || env.Summary["installed"] != 1 {
		t.Fatalf("session_import_targets unexpected envelope: err=%v raw=%s", err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "session_import_targets", "op-2", nil); handled || err != nil {
		t.Fatalf("session_import_targets without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1MemoryExport(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","memories.v1.export"]`)
	var exportBody atomic.Value
	exportBody.Store(`{"exported":1,"items":[{"id":"n1","content":"exported body"}]}`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/memories/export":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(exportBody.Load().(string)))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	outPath := filepath.Join(t.TempDir(), "memories.json")
	payload, _ := json.Marshal(map[string]string{"path": outPath})
	raw, handled, err := m.executeV1Operation(ctx, "memory_export", "op-1", payload)
	if !handled || err != nil || !strings.Contains(string(raw), `"exported":1`) {
		t.Fatalf("memory_export: handled=%v err=%v raw=%s", handled, err, raw)
	}
	written, err := os.ReadFile(outPath)
	if err != nil || !strings.Contains(string(written), `"exported body"`) {
		t.Fatalf("memory_export file read: err=%v content=%s", err, written)
	}

	for _, bad := range []string{
		`{"exported":2,"items":[{"id":"n1"}]}`,
		`{"exported":0,"items":null}`,
		`{"exported":1,"items":[123]}`,
	} {
		exportBody.Store(bad)
		if _, handled, err := m.executeV1Operation(ctx, "memory_export", "op-bad", payload); !handled || err == nil {
			t.Fatalf("memory_export with malformed payload %s must fail, got handled=%v err=%v", bad, handled, err)
		}
		after, err := os.ReadFile(outPath)
		if err != nil || string(after) != string(written) {
			t.Fatalf("memory_export malformed response %s clobbered existing file: err=%v", bad, err)
		}
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "memory_export", "op-3", payload); handled || err != nil {
		t.Fatalf("memory_export without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1SessionImportPreview(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","sessions.v1.import_preview"]`)
	var previewBody atomic.Value
	previewBody.Store(`{"scanned":3,"pending":1,"skipped_imported":2,"deferred_by_limit":0,"by_platform":[{"id":"codex","count":1}],"sessions":[{"id":"s1","platform":"codex"}]}`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/sessions/import/preview":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			if r.URL.Query().Get("id") != "codex" || r.URL.Query().Get("limit") != "50" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(previewBody.Load().(string)))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "session_import_preview", "op-1", json.RawMessage(`{"id":"codex","limit":50}`))
	if !handled || err != nil {
		t.Fatalf("session_import_preview: handled=%v err=%v raw=%s", handled, err, raw)
	}
	var env struct {
		Summary struct {
			DryRun          bool `json:"dry_run"`
			Scanned         int  `json:"scanned"`
			Pending         int  `json:"pending"`
			SkippedImported int  `json:"skipped_imported"`
		} `json:"summary"`
		Details struct {
			Sessions []struct {
				ID string `json:"id"`
			} `json:"sessions"`
		} `json:"details"`
	}
	if err := json.Unmarshal(raw, &env); err != nil || !env.Summary.DryRun || env.Summary.Pending != 1 || len(env.Details.Sessions) != 1 || env.Details.Sessions[0].ID != "s1" {
		t.Fatalf("session_import_preview unexpected envelope: err=%v raw=%s", err, raw)
	}

	for _, bad := range []string{
		`{"scanned":0}`,
		`{"scanned":1,"pending":2,"skipped_imported":0,"deferred_by_limit":0,"by_platform":[],"sessions":[{"id":"s1"}]}`,
	} {
		previewBody.Store(bad)
		if _, handled, err := m.executeV1Operation(ctx, "session_import_preview", "op-bad", json.RawMessage(`{"id":"codex","limit":50}`)); !handled || err == nil {
			t.Fatalf("session_import_preview malformed %s must fail, got handled=%v err=%v", bad, handled, err)
		}
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "session_import_preview", "op-2", json.RawMessage(`{"id":"codex","limit":50}`)); handled || err != nil {
		t.Fatalf("session_import_preview without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1ModelEngine(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","models.v1.engine"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/models/engine":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			if r.Method == http.MethodGet {
				_, _ = w.Write([]byte(`{"engine":"cpu","model":"bge-m3","variants":[{"name":"bge-m3"}],"active_selection":null}`))
				return
			}
			if r.Method == http.MethodPatch {
				var req map[string]string
				if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req["engine"] != "gpu" {
					w.WriteHeader(http.StatusBadRequest)
					return
				}
				_, _ = w.Write([]byte(`{"engine":"gpu","model":"bge-m3","revision":"2","variants":[{"name":"bge-m3"}],"active_selection":null}`))
				return
			}
			w.WriteHeader(http.StatusMethodNotAllowed)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "model_engine", "op-1", nil)
	if !handled || err != nil || !strings.Contains(string(raw), `"engine":"cpu"`) {
		t.Fatalf("model_engine: handled=%v err=%v raw=%s", handled, err, raw)
	}
	raw, handled, err = m.executeV1Operation(ctx, "model_engine_set", "op-2", json.RawMessage(`{"engine":"gpu"}`))
	if !handled || err != nil || !strings.Contains(string(raw), `"engine":"gpu"`) || !strings.Contains(string(raw), `"revision":"2"`) {
		t.Fatalf("model_engine_set: handled=%v err=%v raw=%s", handled, err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "model_engine", "op-3", nil); handled || err != nil {
		t.Fatalf("model_engine without capability should fall back, got handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "model_engine_set", "op-4", json.RawMessage(`{"engine":"gpu"}`)); handled || err != nil {
		t.Fatalf("model_engine_set without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1Capabilities(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","capabilities.v1.read"]`)
	m, closeFn := setupV1TestManager(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/health":
			_, _ = w.Write([]byte(`{"server":"respire","v":1,"pid":42,"account_id":"acc","instance_id":"inst","generation":1}`))
		case "/v1/health":
			_, _ = w.Write([]byte(`{"status":"ready","instance_id":"inst","pid":42,"capabilities":` + caps.Load().(string) + `}`))
		case "/v1/capabilities":
			if r.Header.Get("Authorization") != "Bearer test-bearer-token" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"schema_version":1,"cli_version":"2.0.0","capabilities":{"rerank":false}}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "capabilities", "op-1", nil)
	if !handled || err != nil || !strings.Contains(string(raw), `"schema_version":1`) || !strings.Contains(string(raw), `"command":"capabilities"`) {
		t.Fatalf("capabilities: handled=%v err=%v raw=%s", handled, err, raw)
	}

	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "capabilities", "op-2", nil); handled || err != nil {
		t.Fatalf("capabilities without capability should fall back, got handled=%v err=%v", handled, err)
	}
}

func TestExecuteV1SessionImportApply(t *testing.T) {
	ctx := t.Context()
	var caps atomic.Value
	caps.Store(`["openapi.v1","sessions.v1.import_apply"]`)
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
		case "/v1/sessions/import/apply":
			switch mode.Load().(string) {
			case "ok":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"imported":2,"scanned":3,"skipped_imported":1,"deferred_by_limit":0,"no_installed_stores":false,"by_platform":[{"id":"codex","count":2}]}`))
			case "skip":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"imported":0,"scanned":1,"skipped_imported":1,"deferred_by_limit":0,"no_installed_stores":false,"by_platform":[]}`))
			case "unknown":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"session_import_outcome_unknown","title":"Unknown"}`))
			case "truncated":
				w.Header().Set("Content-Type", "application/problem+json")
				w.WriteHeader(http.StatusConflict)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":409`))
			case "incomplete_empty":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{}`))
			case "incomplete_partial":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"by_platform":[]}`))
			case "incomplete_platform":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"imported":0,"scanned":1,"skipped_imported":0,"deferred_by_limit":0,"no_installed_stores":false,"by_platform":[{}]}`))
			case "negative_count":
				w.Header().Set("Content-Type", "application/json")
				_, _ = w.Write([]byte(`{"imported":-1,"scanned":1,"skipped_imported":0,"deferred_by_limit":0,"no_installed_stores":false,"by_platform":[]}`))
			}
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	})
	defer closeFn()

	raw, handled, err := m.executeV1Operation(ctx, "session_import_apply", "op-1", json.RawMessage(`{"id":"codex","limit":50}`))
	if !handled || err != nil || !strings.Contains(string(raw), `"status":"ok"`) || !strings.Contains(string(raw), `"imported":2`) {
		t.Fatalf("session_import_apply ok: handled=%v err=%v raw=%s", handled, err, raw)
	}
	mode.Store("skip")
	rawSkip, handled, err := m.executeV1Operation(ctx, "session_import_apply", "op-2", nil)
	if !handled || err != nil || !strings.Contains(string(rawSkip), `"status":"skip"`) {
		t.Fatalf("session_import_apply skip: handled=%v err=%v raw=%s", handled, err, rawSkip)
	}
	var unconfirmed *unconfirmedError
	for _, mMode := range []string{"unknown", "truncated", "incomplete_empty", "incomplete_partial", "incomplete_platform", "negative_count"} {
		mode.Store(mMode)
		if _, handled, err := m.executeV1Operation(ctx, "session_import_apply", "op-"+mMode, nil); !handled || !errors.As(err, &unconfirmed) {
			t.Fatalf("session_import_apply %s must return unconfirmedError: handled=%v err=%v", mMode, handled, err)
		}
	}
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "session_import_apply", "op-fb", nil); handled || err != nil {
		t.Fatalf("session_import_apply without capability should fall back, got handled=%v err=%v", handled, err)
	}
}
