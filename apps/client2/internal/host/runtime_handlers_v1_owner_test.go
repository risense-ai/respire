package host

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/google/uuid"
)

func TestExecuteV1OwnerOperations(t *testing.T) {
	ctx := t.Context()
	grantUUID := uuid.MustParse("11111111-2222-3333-4444-555555555555")
	secret := make([]byte, 48)
	for i := range secret {
		secret[i] = byte(i + 1)
	}
	var caps atomic.Value
	caps.Store(`["openapi.v1","auth.handshake.v1","grants.v1.create"]`)
	var dropWrite atomic.Bool
	var failWriteStatus atomic.Int32
	var failWriteCode atomic.Value
	failWriteCode.Store("")
	var expiresIn atomic.Int32
	expiresIn.Store(300)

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
		if r.Method == http.MethodPost && r.URL.Path == "/v1/auth/handshake" {
			proof, ok := strings.CutPrefix(r.Header.Get("X-Respire-Handshake-Proof"), "rhp1_")
			if !ok {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			rawProof, err := hex.DecodeString(proof)
			if err != nil || len(rawProof) != 73 {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			mac := hmac.New(sha256.New, secret[0:32])
			mac.Write([]byte("respire-local-owner-proof-v1\x00"))
			mac.Write(rawProof[:41])
			if !hmac.Equal(rawProof[41:], mac.Sum(nil)) {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			var body struct {
				Scopes []string `json:"scopes"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil || len(body.Scopes) != 1 {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			scope := body.Scopes[0]
			var expectedBit byte
			switch scope {
			case "grants:read":
				expectedBit = 1 << 0
			case "grants:revoke":
				expectedBit = 1 << 1
			case "query-log:read":
				expectedBit = 1 << 3
			case "sync-conflicts:read":
				expectedBit = 1 << 5
			default:
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			if rawProof[40] != expectedBit {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"access_token": "owner-token-" + scope,
				"token_type":   "Bearer",
				"expires_in":   expiresIn.Load(),
				"scopes":       []string{scope},
			})
			return
		}
		if dropWrite.Load() && (r.Method == http.MethodDelete || r.Method == http.MethodPost && r.URL.Path == "/v1/grants") {
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, hjErr := hj.Hijack(); hjErr == nil {
					_ = conn.Close()
					return
				}
			}
		}
		if code := int(failWriteStatus.Load()); code != 0 && r.Method == http.MethodPost && r.URL.Path == "/v1/grants" {
			w.Header().Set("Content-Type", "application/problem+json")
			w.WriteHeader(code)
			errCode, _ := failWriteCode.Load().(string)
			_, _ = w.Write([]byte(`{"status":` + fmt.Sprintf("%d", code) + `,"code":"` + errCode + `","title":"Write failed"}`))
			return
		}

		switch {
		case r.Method == http.MethodGet && r.URL.Path == "/v1/grants":
			if r.Header.Get("Authorization") != "Bearer owner-token-grants:read" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			_, _ = w.Write([]byte(`{"items":[{"id":"` + grantUUID.String() + `","label":"codex","root_id":"` + grantUUID.String() + `","created_at":"2026-12-13T00:00:00Z","revoked":false}]}`))
		case r.Method == http.MethodPost && r.URL.Path == "/v1/grants":
			proof := r.Header.Get("X-Respire-Handshake-Proof")
			rawProof, decErr := hex.DecodeString(strings.TrimPrefix(proof, "rhp1_"))
			if !strings.HasPrefix(proof, "rhp1_") || decErr != nil || len(rawProof) != 73 || rawProof[40] != 1<<6 {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			mac := hmac.New(sha256.New, secret[0:32])
			mac.Write([]byte("respire-local-owner-proof-v1\x00"))
			mac.Write(rawProof[:41])
			if !hmac.Equal(mac.Sum(nil), rawProof[41:]) {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			w.WriteHeader(http.StatusCreated)
			_, _ = w.Write([]byte(`{"grant":{"id":"` + grantUUID.String() + `","label":"reader","root_id":"` + grantUUID.String() + `","created_at":"2026-12-13T00:00:00Z","revoked":false},"token":"grant-secret-token"}`))
		case r.Method == http.MethodDelete && r.URL.Path == "/v1/grants/"+grantUUID.String():
			if r.Header.Get("Authorization") != "Bearer owner-token-grants:revoke" {
				w.WriteHeader(http.StatusUnauthorized)
				return
			}
			w.WriteHeader(http.StatusNoContent)
		case r.Method == http.MethodGet && r.URL.Path == "/v1/sync/conflicts":
			if r.Header.Get("Authorization") != "Bearer owner-token-sync-conflicts:read" || r.URL.Query().Get("include_processed") != "true" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"items":[{"epoch":"e-1","memory_id":"m-1","revision":"2","state":"processed"}]}`))
		case r.Method == http.MethodGet && r.URL.Path == "/v1/query-log":
			if r.Header.Get("Authorization") != "Bearer owner-token-query-log:read" || r.URL.Query().Get("limit") != "10" {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			_, _ = w.Write([]byte(`{"items":[{"id":"q-1","recorded_at":"2026-12-13T00:00:00Z","candidate_count":3,"adopted_count":1,"good_count":1,"bad_count":0}],"stats":{"total":5,"with_adopted":2,"empty_candidates":0,"good_total":1,"bad_total":0}}`))
		default:
			http.NotFound(w, r)
		}
	})
	defer closeFn()

	credDir := filepath.Join(m.DataRoot, "runtime", ".owner-credentials-inst")
	if err := os.MkdirAll(credDir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(credDir, "secret"), secret, 0o600); err != nil {
		t.Fatal(err)
	}

	rawCreate, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`))
	if !handled || err != nil {
		t.Fatalf("grant_create: handled=%v err=%v", handled, err)
	}
	var createEnv struct {
		Summary struct {
			Action string `json:"action"`
		} `json:"summary"`
		Details struct {
			Grant struct {
				ID string `json:"id"`
			} `json:"grant"`
			Token string `json:"token"`
		} `json:"details"`
	}
	if err := json.Unmarshal(rawCreate, &createEnv); err != nil || createEnv.Summary.Action != "create" || createEnv.Details.Grant.ID != grantUUID.String() || createEnv.Details.Token != "grant-secret-token" {
		t.Fatalf("unexpected grant_create envelope: %s", rawCreate)
	}

	rawGrants, handled, err := m.executeV1Operation(ctx, "grant_list", "op-1", nil)
	if !handled || err != nil {
		t.Fatalf("grant_list: handled=%v err=%v", handled, err)
	}
	var listEnv struct {
		Summary struct {
			Count int `json:"count"`
		} `json:"summary"`
		Details []map[string]any `json:"details"`
	}
	if err := json.Unmarshal(rawGrants, &listEnv); err != nil || listEnv.Summary.Count != 1 || len(listEnv.Details) != 1 {
		t.Fatalf("unexpected grant_list envelope: %s", rawGrants)
	}

	rawRevoke, handled, err := m.executeV1Operation(ctx, "grant_revoke", "op-1", json.RawMessage(`{"id":"`+grantUUID.String()+`"}`))
	if !handled || err != nil {
		t.Fatalf("grant_revoke: handled=%v err=%v", handled, err)
	}
	var revokeEnv struct {
		Summary struct {
			Revoked bool `json:"revoked"`
		} `json:"summary"`
	}
	if err := json.Unmarshal(rawRevoke, &revokeEnv); err != nil || !revokeEnv.Summary.Revoked {
		t.Fatalf("unexpected grant_revoke envelope: %s", rawRevoke)
	}

	rawConflicts, handled, err := m.executeV1Operation(ctx, "sync_conflicts", "op-1", json.RawMessage(`{"all":true}`))
	if !handled || err != nil {
		t.Fatalf("sync_conflicts: handled=%v err=%v", handled, err)
	}
	if !strings.Contains(string(rawConflicts), `"memory_id":"m-1"`) {
		t.Fatalf("unexpected sync_conflicts envelope: %s", rawConflicts)
	}

	rawLog, handled, err := m.executeV1Operation(ctx, "query_log", "op-1", json.RawMessage(`{"limit":10}`))
	if !handled || err != nil {
		t.Fatalf("query_log: handled=%v err=%v", handled, err)
	}
	if !strings.Contains(string(rawLog), `"total":5`) || !strings.Contains(string(rawLog), `"id":"q-1"`) {
		t.Fatalf("unexpected query_log envelope: %s", rawLog)
	}

	// query_log(stats:true) falls back cleanly to legacy CLI for daily breakdown
	if _, handled, err := m.executeV1Operation(ctx, "query_log", "op-1", json.RawMessage(`{"stats":true,"limit":1}`)); handled || err != nil {
		t.Fatalf("query_log(stats:true) should fall back, got handled=%v err=%v", handled, err)
	}

	// Invalid grant_revoke ID fails explicitly
	if _, handled, err := m.executeV1Operation(ctx, "grant_revoke", "op-1", json.RawMessage(`{"id":"not-a-uuid"}`)); !handled || err == nil {
		t.Fatalf("grant_revoke invalid UUID should fail, got handled=%v err=%v", handled, err)
	}

	// Transport drop on write wraps unconfirmedError
	var unconf *unconfirmedError
	dropWrite.Store(true)
	if _, handled, err := m.executeV1Operation(ctx, "grant_revoke", "op-1", json.RawMessage(`{"id":"`+grantUUID.String()+`"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on grant_revoke transport drop, got handled=%v err=%v", handled, err)
	}
	dropWrite.Store(false)

	// Out-of-contract handshake lease lifetime (> 300s) is rejected
	expiresIn.Store(301)
	if _, handled, err := m.executeV1Operation(ctx, "grant_list", "op-1", nil); !handled || err == nil {
		t.Fatalf("expires_in=301 should fail, got handled=%v err=%v", handled, err)
	}
	expiresIn.Store(300)

	// Invalid grant_create input fails explicitly
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"not-a-uuid","label":"reader"}`)); !handled || err == nil {
		t.Fatalf("grant_create invalid UUID should fail, got handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"   "}`)); !handled || err == nil {
		t.Fatalf("grant_create blank label should fail, got handled=%v err=%v", handled, err)
	}

	// Multibyte UTF-8 label boundary: 42 CJK chars (126 bytes) succeeds, 43 CJK chars (129 bytes) fails locally
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"`+strings.Repeat("\u4e2d", 42)+`"}`)); !handled || err != nil {
		t.Fatalf("grant_create 126-byte UTF-8 label should succeed, got handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"`+strings.Repeat("\u4e2d", 43)+`"}`)); !handled || err == nil {
		t.Fatalf("grant_create 129-byte UTF-8 label should fail, got handled=%v err=%v", handled, err)
	}

	// Post-dispatch uncertain timeout (grant_create_outcome_unknown) maps to unconfirmedError, while 404 memory_not_found is definite
	failWriteStatus.Store(http.StatusServiceUnavailable)
	failWriteCode.Store("grant_create_outcome_unknown")
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on grant_create_outcome_unknown, got handled=%v err=%v", handled, err)
	}
	failWriteStatus.Store(http.StatusNotFound)
	failWriteCode.Store("memory_not_found")
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`)); !handled || err == nil || errors.As(err, &unconf) {
		t.Fatalf("expected definite error on memory_not_found, got handled=%v err=%v", handled, err)
	}
	failWriteStatus.Store(0)
	failWriteCode.Store("")

	// Transport drop on grant_create write wraps unconfirmedError
	dropWrite.Store(true)
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`)); !handled || !errors.As(err, &unconf) {
		t.Fatalf("expected unconfirmedError on grant_create transport drop, got handled=%v err=%v", handled, err)
	}
	dropWrite.Store(false)

	// Missing grants.v1.create falls back cleanly for grant_create
	caps.Store(`["openapi.v1","auth.handshake.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`)); handled || err != nil {
		t.Fatalf("missing grants.v1.create should fall back, got handled=%v err=%v", handled, err)
	}
	caps.Store(`["openapi.v1","auth.handshake.v1","grants.v1.create"]`)

	// Missing auth.handshake.v1 falls back cleanly
	caps.Store(`["openapi.v1"]`)
	if _, handled, err := m.executeV1Operation(ctx, "grant_list", "op-1", nil); handled || err != nil {
		t.Fatalf("missing auth.handshake.v1 should fall back, got handled=%v err=%v", handled, err)
	}
	caps.Store(`["openapi.v1","auth.handshake.v1","grants.v1.create"]`)

	// Missing .owner-credentials falls back cleanly for grant_list, but fails closed for grant_create when grants.v1.create is advertised
	if err := os.Remove(filepath.Join(credDir, "secret")); err != nil {
		t.Fatal(err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "grant_list", "op-1", nil); handled || err != nil {
		t.Fatalf("missing owner credentials should fall back for grant_list, got handled=%v err=%v", handled, err)
	}
	if _, handled, err := m.executeV1Operation(ctx, "grant_create", "op-1", json.RawMessage(`{"root":"`+grantUUID.String()+`","label":"reader"}`)); !handled || err == nil {
		t.Fatalf("missing owner credentials should fail closed for grant_create, got handled=%v err=%v", handled, err)
	}
}
