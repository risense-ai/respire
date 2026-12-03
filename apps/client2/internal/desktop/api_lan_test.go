package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestLanBridgeRejectsUnsafeRequests(t *testing.T) {
	d := &desktop{}
	for _, path := range []string{"/api/lan-set", "/api/lan-token-reset", "/api/lan-token-revoke"} {
		for _, tc := range []struct {
			method, client, media, body string
			status                      int
		}{
			{"GET", "1", "application/json", "{}", 403},
			{"POST", "", "application/json", "{}", 403},
			{"POST", "1", "text/plain", "{}", 403},
			{"POST", "1", "application/json-bogus", "{}", 403},
			{"POST", "1", "application/json", "null", 400},
			{"POST", "1", "application/json", "[]", 400},
			{"POST", "1", "application/json", `{"enabled":null}`, 400},
			{"POST", "1", "application/json", `{"enabled":"true"}`, 400},
			{"POST", "1", "application/json", `{"theme":"dark"}`, 400},
			{"POST", "1", "application/json", `{} {}`, 400},
		} {
			r := httptest.NewRequest(tc.method, path, strings.NewReader(tc.body))
			r.Header.Set("X-Respire-Client", tc.client)
			r.Header.Set("Content-Type", tc.media)
			w := httptest.NewRecorder()
			if !d.lanActionRoute(w, r) || w.Code != tc.status || w.Header().Get("Cache-Control") != "no-store" {
				t.Fatalf("%s %+v: %d %s", path, tc, w.Code, w.Body)
			}
		}
	}
	for _, tc := range []struct{ path, body string }{{"/api/lan-set", "{}"}, {"/api/lan-token-reset", `{"enabled":true}`}, {"/api/lan-token-revoke", `{"enabled":false}`}} {
		r := httptest.NewRequest("POST", tc.path, strings.NewReader(tc.body))
		r.Header.Set("X-Respire-Client", "1")
		r.Header.Set("Content-Type", "application/json")
		w := httptest.NewRecorder()
		d.lanActionRoute(w, r)
		if w.Code != 400 {
			t.Fatalf("%s accepted %s", tc.path, tc.body)
		}
	}
}

func TestLanBridgeTokenResponses(t *testing.T) {
	const token = "rsrs_lan_80619354653914835965254052656630"
	for _, path := range []string{"/api/lan-token-reset", "/api/lan-token-revoke"} {
		for _, tc := range []struct {
			name string
			err  error
		}{
			{"success", nil},
			{"error", errors.New("Runtime is not running")},
		} {
			t.Run(path+"/"+tc.name, func(t *testing.T) {
				r := httptest.NewRequest("POST", path, strings.NewReader("{}"))
				r.Header.Set("X-Respire-Client", "1")
				r.Header.Set("Content-Type", "application/json; charset=utf-8")
				var resetCalls, revokeCalls int
				hooks := lanTokenHooks{
					resetLanToken: func(ctx context.Context) (string, error) {
						resetCalls++
						if ctx != r.Context() {
							t.Error("reset did not receive the request context")
						}
						return token, tc.err
					},
					revokeLanToken: func(ctx context.Context) error {
						revokeCalls++
						if ctx != r.Context() {
							t.Error("revoke did not receive the request context")
						}
						return tc.err
					},
				}
				d := &desktop{}
				w := httptest.NewRecorder()
				d.handler(http.NotFoundHandler(), hooks).ServeHTTP(w, r)
				if path == "/api/lan-token-reset" && (resetCalls != 1 || revokeCalls != 0) || path == "/api/lan-token-revoke" && (resetCalls != 0 || revokeCalls != 1) {
					t.Fatalf("unexpected token calls: reset=%d revoke=%d", resetCalls, revokeCalls)
				}
				var response struct {
					OK     bool           `json:"ok"`
					Result map[string]any `json:"result"`
					Error  string         `json:"error"`
				}
				if err := json.Unmarshal(w.Body.Bytes(), &response); err != nil {
					t.Fatal(err)
				}
				if w.Header().Get("Cache-Control") != "no-store" {
					t.Fatalf("unexpected cache policy: %s", w.Header().Get("Cache-Control"))
				}
				if tc.err != nil {
					if w.Code != http.StatusInternalServerError || response.OK || response.Error != tc.err.Error() || response.Result != nil || strings.Contains(w.Body.String(), token) {
						t.Fatalf("%d %s", w.Code, w.Body)
					}
					return
				}
				if w.Code != http.StatusOK || !response.OK || response.Error != "" {
					t.Fatalf("%d %s", w.Code, w.Body)
				}
				if path == "/api/lan-token-reset" {
					if response.Result["token"] != token || response.Result["lanTokenSource"] != "hash" || response.Result["displayedOnce"] != true {
						t.Fatal(response.Result)
					}
				} else if response.Result["revoked"] != true || response.Result["lanTokenSource"] != "none" {
					t.Fatal(response.Result)
				}
			})
		}
	}
}
