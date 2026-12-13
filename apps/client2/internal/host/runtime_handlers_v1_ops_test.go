package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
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
