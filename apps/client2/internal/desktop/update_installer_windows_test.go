package desktop

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/wailsapp/wails/v3/pkg/updater"
)

func installerRelease(payload []byte) *updater.Release {
	digest := sha256.Sum256(payload)
	const name = "respire-windows-amd64-setup.exe"
	return &updater.Release{
		Version: "3.0.0", Channel: "stable",
		Artifact:     updater.Artifact{Filename: name, Arch: "amd64", Platform: "windows", Size: int64(len(payload))},
		Verification: &updater.Verification{DigestAlgo: "sha256", Digest: digest[:]},
		Metadata: map[string]any{
			"respire.update-kind":   "windows-installer",
			"respire.component-url": "https://github.com/risense-ai/respire/releases/download/client2-v3.0.0/" + name,
		},
	}
}

func TestWindowsInstallerRejectsCorruptOrOversizedPayload(t *testing.T) {
	payload := []byte("verified synthetic installer")
	for _, mode := range []string{"digest", "declared-size", "stream-size", "manifest-size"} {
		t.Run(mode, func(t *testing.T) {
			release := installerRelease(payload)
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
				switch mode {
				case "digest":
					w.Write(bytes.Repeat([]byte("x"), len(payload)))
				case "stream-size":
					w.(http.Flusher).Flush()
					w.Write(append(payload, '!'))
				default:
					w.Write(append(payload, '!'))
				}
			}))
			defer server.Close()
			p := releaseProvider{client: server.Client(), candidates: func(string) []string { return []string{server.URL} }}
			if mode == "manifest-size" {
				release.Artifact.Size = maxInstallerSize + 1
			}
			dir := t.TempDir()
			launches, quits := 0, 0
			err := installWindowsUpdate(t.Context(), p, release, dir, false, nil,
				func(string, bool) error { launches++; return nil }, func() { quits++ })
			if err == nil || launches != 0 || quits != 0 {
				t.Fatalf("err=%v launches=%d quits=%d", err, launches, quits)
			}
			entries, err := os.ReadDir(dir)
			if err != nil || len(entries) != 0 {
				t.Fatalf("rejected payload left files: %v, %v", entries, err)
			}
		})
	}
}

func TestWindowsInstallerMirrorFallbackResetsPartialDownload(t *testing.T) {
	payload := []byte("verified synthetic installer")
	requests := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests++
		if r.URL.Path == "/primary" {
			// A corrupt body must be discarded before trying the next candidate.
			io.WriteString(w, "corrupt primary response")
			return
		}
		w.Write(payload)
	}))
	defer server.Close()
	p := releaseProvider{client: server.Client(), candidates: func(string) []string {
		return []string{server.URL + "/primary", server.URL + "/mirror"}
	}}
	quits := 0
	err := installWindowsUpdate(t.Context(), p, installerRelease(payload), t.TempDir(), true, nil,
		func(path string, tray bool) error {
			got, err := os.ReadFile(path)
			if err != nil || !bytes.Equal(got, payload) || !tray || !strings.HasSuffix(path, "setup-3.0.0.exe") {
				t.Fatalf("launched payload=%q tray=%v path=%s err=%v", got, tray, path, err)
			}
			if _, err := os.Stat(path + ".part"); !errors.Is(err, os.ErrNotExist) {
				t.Fatalf("part file still exists: %v", err)
			}
			return nil
		}, func() { quits++ })
	if err != nil || requests != 2 || quits != 1 {
		t.Fatalf("err=%v requests=%d quits=%d", err, requests, quits)
	}
}

func TestWindowsInstallerLaunchFailureRestoresUpdateState(t *testing.T) {
	payload := []byte("verified synthetic installer")
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write(payload) }))
	defer server.Close()
	p := releaseProvider{client: server.Client(), candidates: func(string) []string { return []string{server.URL} }}
	u := &updateChecks{snapshot: updateSnapshot{Available: true}}
	failure := errors.New("synthetic launch failure")
	quits := 0
	err := u.apply(t.Context(), func(ctx context.Context) (bool, error) {
		return true, installWindowsUpdate(ctx, p, installerRelease(payload), t.TempDir(), false, nil,
			func(string, bool) error { return failure }, func() { quits++ })
	})
	snapshot := u.current()
	if !errors.Is(err, failure) || quits != 0 || snapshot.Updating || !snapshot.Available || snapshot.Error != failure.Error() {
		t.Fatalf("err=%v quits=%d snapshot=%+v", err, quits, snapshot)
	}
}

func TestWindowsInstallerDefersWhenOperationStartsDuringDownload(t *testing.T) {
	payload := []byte("verified synthetic installer")
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write(payload) }))
	defer server.Close()
	p := releaseProvider{client: server.Client(), candidates: func(string) []string { return []string{server.URL} }}
	dir := t.TempDir()
	launches, quits := 0, 0
	err := installWindowsUpdate(t.Context(), p, installerRelease(payload), dir, false,
		func() bool { return false },
		func(string, bool) error { launches++; return nil },
		func() { quits++ })
	if err != nil || launches != 0 || quits != 0 {
		t.Fatalf("err=%v launches=%d quits=%d", err, launches, quits)
	}
	final := filepath.Join(dir, "respire-windows-amd64-setup-3.0.0.exe")
	if _, err := os.Stat(final); err != nil {
		t.Fatalf("expected verified installer to be retained at %s: %v", final, err)
	}
}

func TestWindowsInstallerCacheCleanup(t *testing.T) {
	dir := t.TempDir()
	for name := range map[string]bool{
		"respire-windows-amd64-setup-2.0.0.exe":       true,
		"respire-windows-arm64-setup-3.0.0.exe":       true,
		"respire-windows-amd64-setup-3.0.0-dev.1.exe": true,
		"respire-windows-amd64-setup-4.0.0.exe.part":  true,
		"respire-windows-amd64-setup-4.0.0.exe":       false,
		"respire-windows-amd64-setup-invalid.exe":     false,
		"unrelated.part": false,
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("fixture"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	if err := cleanupWindowsInstallers(dir, "3.0.0"); err != nil {
		t.Fatal(err)
	}
	entries, err := os.ReadDir(dir)
	if err != nil || len(entries) != 3 {
		t.Fatalf("remaining=%v err=%v", entries, err)
	}
	for _, name := range []string{"respire-windows-amd64-setup-4.0.0.exe", "respire-windows-amd64-setup-invalid.exe", "unrelated.part"} {
		if _, err := os.Stat(filepath.Join(dir, name)); err != nil {
			t.Fatalf("retained file %s: %v", name, err)
		}
	}
}
