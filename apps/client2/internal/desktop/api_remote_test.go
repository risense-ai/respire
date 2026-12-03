package desktop

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/wailsapp/wails/v3/pkg/application"
	"respire-client2/internal/host"
)

func remoteDesktop(t *testing.T, remote bool) *desktop {
	t.Helper()
	root := t.TempDir()
	t.Setenv("RSRS_DATA_DIR", root)
	t.Setenv("RSRS_RPC_PORT", "15169")
	if remote {
		if err := os.WriteFile(filepath.Join(root, "client.json"), []byte(`{"runtime_mode":"remote","remote_url":"http://127.0.0.1:1"}`), 0600); err != nil {
			t.Fatal(err)
		}
	}
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	return &desktop{m: m, app: application.New(application.Options{Name: "Remote bridge test"})}
}

func remoteRequest(d *desktop, method, path, body, media, client string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, path, strings.NewReader(body))
	r.Header.Set("Content-Type", media)
	r.Header.Set("X-Respire-Client", client)
	w := httptest.NewRecorder()
	d.handler(http.NotFoundHandler()).ServeHTTP(w, r)
	return w
}

func TestRemoteBridgeStrictJSONAndNoStore(t *testing.T) {
	d := remoteDesktop(t, false)
	for _, path := range []string{"/api/remote-config", "/api/remote-token-clear"} {
		for _, body := range []string{"null", "[]", `{} {}`, `{"unknown":true}`, `{"token":null}`, `{"remoteUrl":42}`, `{"theme":"dark"}`} {
			w := remoteRequest(d, "POST", path, body, "application/json", "1")
			if w.Code != 400 || w.Header().Get("Cache-Control") != "no-store" {
				t.Fatalf("%s %s: %d %s", path, body, w.Code, w.Body)
			}
		}
		for _, media := range []string{"text/plain", "application/json-bogus"} {
			w := remoteRequest(d, "POST", path, "{}", media, "1")
			if w.Code != 403 {
				t.Fatalf("accepted %s", media)
			}
		}
		if w := remoteRequest(d, "GET", path, "{}", "application/json", "1"); w.Code != 403 {
			t.Fatal(w.Code)
		}
		if w := remoteRequest(d, "POST", path, "{}", "application/json", ""); w.Code != 403 {
			t.Fatal(w.Code)
		}
	}
	w := remoteRequest(d, "POST", "/api/remote-config", `{"mode":"local","remoteUrl":""}`, "application/json", "1")
	if w.Code != 200 || !strings.Contains(w.Body.String(), `"mode":"local"`) {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	w = remoteRequest(d, "POST", "/api/remote-config", `{"mode":"remote","remoteUrl":"http://user:secret@host","token":"never-echo-this"}`, "application/json", "1")
	if w.Code != 400 || strings.Contains(w.Body.String(), "never-echo-this") || strings.Contains(w.Body.String(), "user:secret") {
		t.Fatalf("unsafe error: %s", w.Body)
	}
}

func TestRemoteBridgeBlocksHostActionsAndReportsState(t *testing.T) {
	d := remoteDesktop(t, true)
	for _, path := range []string{"/api/start", "/api/stop", "/api/runtime-update", "/api/runtime-restart", "/api/autostart"} {
		w := remoteRequest(d, "POST", path, "{}", "application/json", "1")
		if !strings.Contains(w.Body.String(), host.ErrRemoteModeHostActionDisabled.Error()) {
			t.Fatalf("%s: %s", path, w.Body)
		}
	}
	w := remoteRequest(d, "POST", "/api/execute", `{"name":"data_dir_set","args":{"dir":"C:/unused"},"confirmed":true}`, "application/json", "1")
	if !strings.Contains(w.Body.String(), host.ErrRemoteModeHostActionDisabled.Error()) {
		t.Fatal(w.Body)
	}
	w = remoteRequest(d, "GET", "/api/state", "", "", "")
	var response struct {
		OK     bool
		Result struct {
			Managed   bool
			Autostart bool
			Endpoint  string
			Remote    host.RemoteState
		}
	}
	if err := json.Unmarshal(w.Body.Bytes(), &response); err != nil {
		t.Fatal(err)
	}
	if !response.OK || response.Result.Managed || response.Result.Autostart || response.Result.Endpoint != "http://127.0.0.1:1" || response.Result.Remote.Mode != "remote" || w.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
}
