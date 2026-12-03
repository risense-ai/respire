package desktop

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"respire-client2/internal/host"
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
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(root, "runtime"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "runtime", "token"), []byte("local-token"), 0600); err != nil {
		t.Fatal(err)
	}
	const token = "rsrs_lan_80619354653914835965254052656630"
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer local-token" {
			t.Error("missing local credential")
		}
		if r.Method == "DELETE" {
			w.WriteHeader(204)
		} else {
			io.WriteString(w, `{"token":"`+token+`"}`)
		}
	}))
	defer server.Close()
	d := &desktop{m: &host.Manager{DataRoot: root, Endpoint: server.URL}}
	for _, path := range []string{"/api/lan-token-reset", "/api/lan-token-revoke"} {
		r := httptest.NewRequest("POST", path, strings.NewReader("{}"))
		r.Header.Set("X-Respire-Client", "1")
		r.Header.Set("Content-Type", "application/json; charset=utf-8")
		w := httptest.NewRecorder()
		d.handler(http.NotFoundHandler()).ServeHTTP(w, r)
		var response struct {
			OK     bool           `json:"ok"`
			Result map[string]any `json:"result"`
		}
		if err := json.Unmarshal(w.Body.Bytes(), &response); err != nil {
			t.Fatal(err)
		}
		if w.Code != 200 || !response.OK || w.Header().Get("Cache-Control") != "no-store" {
			t.Fatalf("%d %s", w.Code, w.Body)
		}
		if path == "/api/lan-token-reset" {
			if response.Result["token"] != token || response.Result["lanTokenSource"] != "hash" || response.Result["displayedOnce"] != true {
				t.Fatal(response.Result)
			}
		} else if response.Result["revoked"] != true || response.Result["lanTokenSource"] != "none" {
			t.Fatal(response.Result)
		}
	}
}
