package desktop

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"runtime"
	"sync/atomic"
	"testing"

	"respire-client2/internal/host"
)

func TestDesktopLibraryCreate(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	profile := root
	if runtime.GOOS == "windows" {
		profile = `\\?\` + host.WindowsDOSPath(root)
	}
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		if r.Header.Get("Authorization") != "Bearer fixture" {
			t.Error("missing local authorization")
		}
		w.Header().Set("Content-Type", "application/json")
		switch r.Method + " " + r.URL.RequestURI() {
		case "GET /v1/health":
			json.NewEncoder(w).Encode(map[string]any{"status": "degraded", "capabilities": []string{"library.create.v1", "readiness.v1"},
				"store_ready": false, "instance_id": "fixture", "generation": 7, "data_dir": profile,
				"readiness": map[string]string{"local": "uninitialized", "migration": "unknown", "sync": "unavailable"}})
		case "POST /v1/library/create":
			var target host.LibraryDestination
			if json.NewDecoder(r.Body).Decode(&target) != nil || target.DataDir != profile {
				t.Error("lost canonical destination")
			}
			w.WriteHeader(http.StatusCreated)
			json.NewEncoder(w).Encode(map[string]string{"local": "ready"})
		default:
			t.Error("unexpected Runtime request")
		}
	}))
	defer server.Close()
	d := &desktop{m: &host.Manager{DataRoot: root, Endpoint: server.URL}}
	handler := d.handler(http.NotFoundHandler())
	request := func(route string, body []byte, authorized bool) *httptest.ResponseRecorder {
		r := httptest.NewRequest(http.MethodPost, route, bytes.NewReader(body))
		r.Header.Set("Content-Type", "application/json")
		if authorized {
			r.Header.Set("X-Respire-Client", "1")
		}
		w := httptest.NewRecorder()
		handler.ServeHTTP(w, r)
		return w
	}
	target := host.LibraryDestination{DataDir: profile, InstanceId: "fixture", Generation: 7}
	body, err := json.Marshal(scrubDesktopResult(target))
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("RSRS_RPC_TOKEN", "")
	for _, route := range []string{"/api/library-create", "/api/library-migrate"} {
		if request(route+"?extra=1", body, true).Code != http.StatusBadRequest ||
			request(route, body, false).Code != http.StatusForbidden || request(route, []byte(`{"unknown":1}`), true).Code != http.StatusBadRequest ||
			request(route, append(bytes.Clone(body), '0'), true).Code != http.StatusBadRequest {
			t.Fatal("invalid bridge request admitted")
		}
		if !bytes.Contains(request(route, body, true).Body.Bytes(), []byte(`"ok":false`)) || calls.Load() != 0 {
			t.Fatal("missing bearer admitted")
		}
	}
	t.Setenv("RSRS_RPC_TOKEN", "fixture")
	response := request("/api/library-create", body, true)
	if !bytes.Contains(response.Body.Bytes(), []byte(`"ok":true`)) || calls.Load() != 2 {
		t.Fatal(response.Body.String(), calls.Load())
	}
}
