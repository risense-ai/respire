package host

import (
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"sync/atomic"
	"testing"
)

func TestExecuteV1IndexRebuild(t *testing.T) {
	ctx := t.Context()
	m := v1TestManager(t, []string{"openapi.v1", "index.v1.rebuild"}, func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/index/rebuild":
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusAccepted)
			_, _ = w.Write([]byte(`{"operation_id":"op-rebuild-1","status":"pending"}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/operations/op-rebuild-1":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"operation_id":"op-rebuild-1","kind":"index_rebuild","state":"completed","progress_percent":100,"result":{"reembedded":42,"dims":768}}`))
		default:
			http.NotFound(w, r)
		}
	})

	raw, handled, err := m.executeV1Operation(ctx, "index_rebuild", "op-1", nil)
	if !handled || err != nil {
		t.Fatalf("index_rebuild empty input: handled=%v err=%v", handled, err)
	}
	var env struct {
		Command string `json:"command"`
		Status  string `json:"status"`
		Summary struct {
			OperationID string `json:"operation_id"`
			Reembedded  int    `json:"reembedded"`
			Dims        int    `json:"dims"`
		} `json:"summary"`
	}
	if err := json.Unmarshal(raw, &env); err != nil || env.Command != "reembed" || env.Status != "ok" || env.Summary.OperationID != "op-rebuild-1" || env.Summary.Reembedded != 42 || env.Summary.Dims != 768 {
		t.Fatalf("unexpected index_rebuild envelope: %s", raw)
	}

	var polls atomic.Int32
	mInterrupted := v1TestManager(t, []string{"openapi.v1", "index.v1.rebuild"}, func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/index/rebuild":
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusAccepted)
			_, _ = w.Write([]byte(`{"operation_id":"op-rebuild-2","status":"pending"}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/operations/op-rebuild-2":
			w.Header().Set("Content-Type", "application/json")
			if polls.Add(1) == 1 {
				w.WriteHeader(http.StatusServiceUnavailable)
				_, _ = w.Write([]byte(`{"type":"about:blank","status":503,"code":"runtime_unavailable","title":"Busy"}`))
				return
			}
			_, _ = w.Write([]byte(`{"operation_id":"op-rebuild-2","kind":"index_rebuild","state":"completed","progress_percent":100,"result":{"reembedded":42,"dims":768}}`))
		default:
			http.NotFound(w, r)
		}
	})
	mInterrupted.mu.Lock()
	if mInterrupted.jobs == nil {
		mInterrupted.jobs = map[string]*Operation{}
	}
	mInterrupted.jobs["op-rec-1"] = &Operation{ID: "op-rec-1", Name: "index_rebuild", State: "running", write: true}
	mInterrupted.mu.Unlock()
	_, handled, err = mInterrupted.executeV1Operation(ctx, "index_rebuild", "op-rec-1", nil)
	var unconfirmed *unconfirmedError
	if !handled || !errors.As(err, &unconfirmed) {
		t.Fatalf("interrupted index_rebuild should return unconfirmedError: handled=%v err=%v", handled, err)
	}
	mInterrupted.mu.Lock()
	mInterrupted.jobs["op-rec-1"].State = "unconfirmed"
	mInterrupted.mu.Unlock()
	recovered, err := mInterrupted.Recover("op-rec-1")
	if err != nil {
		t.Fatalf("Recover index_rebuild: %v", err)
	}
	if err := json.Unmarshal(recovered.Envelope, &env); err != nil || env.Command != "reembed" || env.Status != "ok" || env.Summary.OperationID != "op-rebuild-2" || env.Summary.Reembedded != 42 || env.Summary.Dims != 768 {
		t.Fatalf("unexpected recovered index_rebuild envelope: %s", recovered.Envelope)
	}

	blocker := filepath.Join(t.TempDir(), "not-a-dir")
	if err := os.WriteFile(blocker, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	var mPersistFail *Manager
	mPersistFail = v1TestManager(t, []string{"openapi.v1", "index.v1.rebuild"}, func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost && r.URL.Path == "/v1/index/rebuild" {
			mPersistFail.mu.Lock()
			mPersistFail.Root = blocker
			mPersistFail.mu.Unlock()
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusAccepted)
			_, _ = w.Write([]byte(`{"operation_id":"op-rebuild-3","status":"pending"}`))
			return
		}
		t.Fatalf("unexpected request after post-202 persistence failure: %s %s", r.Method, r.URL.Path)
	})
	mPersistFail.mu.Lock()
	mPersistFail.jobs = map[string]*Operation{"op-pf-1": {ID: "op-pf-1", Name: "index_rebuild", State: "running", write: true}}
	mPersistFail.mu.Unlock()
	if _, handled, err := mPersistFail.executeV1Operation(ctx, "index_rebuild", "op-pf-1", nil); !handled || !errors.As(err, &unconfirmed) || errors.Unwrap(err) == nil {
		t.Fatalf("persist failure after 202 should return unconfirmedError with cause: handled=%v err=%v", handled, err)
	}

	mBusy := v1TestManager(t, []string{"openapi.v1", "index.v1.rebuild"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/problem+json")
		w.WriteHeader(http.StatusConflict)
		_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"operation_in_progress","title":"Busy"}`))
	})
	if _, handled, err := mBusy.executeV1Operation(ctx, "index_rebuild", "op-busy-1", nil); !handled || err == nil || errors.As(err, &unconfirmed) {
		t.Fatalf("definitive 409 operation_in_progress must not be unconfirmed: handled=%v err=%v", handled, err)
	}

	mTruncated409 := v1TestManager(t, []string{"openapi.v1", "index.v1.rebuild"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/problem+json")
		w.WriteHeader(http.StatusConflict)
		_, _ = w.Write([]byte(`{"type":"about:blank","status":409`))
	})
	if _, handled, err := mTruncated409.executeV1Operation(ctx, "index_rebuild", "op-trunc-409", nil); !handled || !errors.As(err, &unconfirmed) {
		t.Fatalf("truncated 409 response must stay unconfirmed: handled=%v err=%v", handled, err)
	}

	if _, handled, err := m.executeV1Operation(ctx, "index_rebuild", "op-2", json.RawMessage(`{"extra":true}`)); !handled || err == nil {
		t.Fatalf("index_rebuild with extra arg should fail: handled=%v err=%v", handled, err)
	}

	mFallback := v1TestManager(t, []string{"openapi.v1"}, func(w http.ResponseWriter, r *http.Request) {
		http.NotFound(w, r)
	})
	if _, handled, err := mFallback.executeV1Operation(ctx, "index_rebuild", "op-3", nil); handled || err != nil {
		t.Fatalf("missing index.v1.rebuild should fall back, got handled=%v err=%v", handled, err)
	}
}
