package host

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestRuntimeUpdateRetainsOnlyVerifiedNewerSelection(t *testing.T) {
	buildPayload(t, "1.2.3")
	payload, err := readBootstrapPayload()
	if err != nil {
		t.Fatal(err)
	}
	m := newInstallTestManager(t)
	if err := m.publishRuntime(payload.Metadata, stageBootstrapRuntime(payload.Dir), true); err != nil {
		t.Fatal(err)
	}
	selected := InstalledRuntime{Version: payload.Metadata.RuntimeVersion, SHA256: payload.Metadata.BinaryHash}
	if err := m.selectRuntime(selected); err != nil {
		t.Fatal(err)
	}
	installation := m.DataRoot
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{
			"server": "respire", "v": 1, "pid": os.Getpid(), "bin": selected.Version,
			"runtime_version": selected.Version, "image_sha256": selected.SHA256,
			"installation_root": installation, "exe": filepath.Join(m.runtimeDir(selected.Version), runtimeBinary()),
		})
	}))
	defer server.Close()
	m.Endpoint = server.URL
	for _, tc := range []struct {
		version, hash string
		current       bool
	}{
		{selected.Version, selected.SHA256, true},
		{"1.0.20", strings.Repeat("a", 64), true},
		{"1.0.22", strings.Repeat("a", 64), false},
		{selected.Version, strings.Repeat("a", 64), false},
	} {
		current, err := m.RuntimeIsCurrent(t.Context(), InstalledRuntime{Version: tc.version, SHA256: tc.hash})
		if err != nil || current != tc.current {
			t.Fatalf("target=%s: current=%t want=%t err=%v", tc.version, current, tc.current, err)
		}
	}
	installation = t.TempDir()
	if current, err := m.RuntimeIsCurrent(t.Context(), InstalledRuntime{Version: "1.0.20"}); err != nil || current {
		t.Fatalf("foreign Runtime accepted: %t / %v", current, err)
	}
	installation = m.DataRoot
	if err := os.WriteFile(filepath.Join(m.runtimeDir(selected.Version), runtimeBinary()), []byte("tampered"), 0700); err != nil {
		t.Fatal(err)
	}
	if current, err := m.RuntimeIsCurrent(t.Context(), InstalledRuntime{Version: "1.0.20"}); err == nil || current {
		t.Fatalf("unverified newer Runtime accepted: %t / %v", current, err)
	}
}
