package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestRuntimeSDKMemorySharePreviewAndImport(t *testing.T) {
	ctx := context.Background()
	shareFile := filepath.Join(t.TempDir(), "share.txt")
	if err := os.WriteFile(shareFile, []byte(`{"v":1,"kind":"subtree","root_title":"Shared","items":[{"id":"1","title":"Shared","content":"hello"}]}`), 0o600); err != nil {
		t.Fatal(err)
	}
	inputJSON, _ := json.Marshal(map[string]any{"path": shareFile, "parent": "p1", "title": "Override"})

	m := v1TestManager(t, []string{"openapi.v1", "memories.v1.share.import"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/v1/memories/share/preview":
			_, _ = w.Write([]byte(`{"root_title":"Override","count":1,"chars":5,"from":"mock","candidates":[],"hint":"share-import"}`))
		case "/v1/memories/share/import":
			_, _ = w.Write([]byte(`{"root_title":"Override","imported":1,"skipped":0,"reattached":0,"orphaned":0,"parent":"p1"}`))
		default:
			http.NotFound(w, r)
		}
	})

	rawPreview, handled, err := m.executeV1Operation(ctx, "memory_share_preview", "op-prev-1", inputJSON)
	if !handled || err != nil || !strings.Contains(string(rawPreview), `"need_go":true`) {
		t.Fatalf("memory_share_preview failed: handled=%v err=%v raw=%s", handled, err, rawPreview)
	}

	rawImport, handled, err := m.executeV1Operation(ctx, "memory_share_import", "op-imp-1", inputJSON)
	if !handled || err != nil || !strings.Contains(string(rawImport), `"imported":1`) {
		t.Fatalf("memory_share_import failed: handled=%v err=%v raw=%s", handled, err, rawImport)
	}

	var unconfirmed *unconfirmedError
	mUnknown := v1TestManager(t, []string{"openapi.v1", "memories.v1.share.import"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/problem+json")
		w.WriteHeader(http.StatusConflict)
		_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"share_import_outcome_unknown","title":"Unknown"}`))
	})
	if _, handled, err := mUnknown.executeV1Operation(ctx, "memory_share_import", "op-imp-unk", inputJSON); !handled || !errors.As(err, &unconfirmed) {
		t.Fatalf("share_import_outcome_unknown must return unconfirmedError: handled=%v err=%v", handled, err)
	}

	mTrunc := v1TestManager(t, []string{"openapi.v1", "memories.v1.share.import"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/problem+json")
		w.WriteHeader(http.StatusConflict)
		_, _ = w.Write([]byte(`{"type":"about:blank","status":409`))
	})
	if _, handled, err := mTrunc.executeV1Operation(ctx, "memory_share_import", "op-imp-trunc", inputJSON); !handled || !errors.As(err, &unconfirmed) {
		t.Fatalf("truncated 409 must return unconfirmedError: handled=%v err=%v", handled, err)
	}

	mConflict := v1TestManager(t, []string{"openapi.v1", "memories.v1.share.import"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/problem+json")
		w.WriteHeader(http.StatusConflict)
		_, _ = w.Write([]byte(`{"type":"about:blank","status":409,"code":"share_import_conflict","title":"Conflict"}`))
	})
	if _, handled, err := mConflict.executeV1Operation(ctx, "memory_share_import", "op-imp-conf", inputJSON); !handled || err == nil || errors.As(err, &unconfirmed) {
		t.Fatalf("definitive share_import_conflict must not be unconfirmed: handled=%v err=%v", handled, err)
	}

	mFallback := v1TestManager(t, []string{"openapi.v1"}, func(w http.ResponseWriter, r *http.Request) {
		http.NotFound(w, r)
	})
	if _, handled, err := mFallback.executeV1Operation(ctx, "memory_share_preview", "op-fb", inputJSON); handled || err != nil {
		t.Fatalf("missing capability should fall back: handled=%v err=%v", handled, err)
	}

	mWarn := v1TestManager(t, []string{"openapi.v1", "memories.v1.share.import"}, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"root_title":"Root","imported":1,"skipped":1,"reattached":0,"orphaned":0,"parent":""}`))
	})
	warnOut, handled, err := mWarn.executeV1Operation(ctx, "memory_share_import", "op-imp-warn", inputJSON)
	if !handled || err != nil {
		t.Fatalf("partial import failed: handled=%v err=%v", handled, err)
	}
	if !strings.Contains(string(warnOut), `"status":"warn"`) {
		t.Fatalf("partial import must emit warn status, got: %s", string(warnOut))
	}

	if _, err := memoryCommands["memory_share_import"].build(json.RawMessage(`{"path":"` + filepath.ToSlash(shareFile) + `","force":true}`)); err != nil {
		t.Fatalf("memory_share_import spec must accept force: %v", err)
	}
	if _, err := memoryCommands["memory_share_preview"].build(json.RawMessage(`{"path":"` + filepath.ToSlash(shareFile) + `","title":"Custom"}`)); err != nil {
		t.Fatalf("memory_share_preview spec must accept title: %v", err)
	}
}
