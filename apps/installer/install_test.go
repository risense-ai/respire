package main

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func buildTestPayload(t *testing.T, osName string, marker []byte) ([]byte, string) {
	t.Helper()
	var buf bytes.Buffer
	switch osName {
	case "windows":
		// Pad beyond 65536 bytes so Range: bytes=0-65535 probing is exercised end-to-end.
		raw := append(append([]byte("MZ"), marker...), bytes.Repeat([]byte{0x41}, 70000)...)
		sum := sha256.Sum256(raw)
		return raw, hex.EncodeToString(sum[:])
	case "linux":
		gz := gzip.NewWriter(&buf)
		tw := tar.NewWriter(gz)
		binData := append(append([]byte("#!/bin/sh\n# "), marker...), bytes.Repeat([]byte{'x'}, 70000)...)
		if err := tw.WriteHeader(&tar.Header{Name: "respire", Mode: 0755, Size: int64(len(binData))}); err != nil {
			t.Fatal(err)
		}
		if _, err := tw.Write(binData); err != nil {
			t.Fatal(err)
		}
		_ = tw.Close()
		_ = gz.Close()
	case "darwin":
		zw := zip.NewWriter(&buf)
		fw, err := zw.Create("Respire.app/Contents/MacOS/Respire")
		if err != nil {
			t.Fatal(err)
		}
		binData := append(append([]byte("#!/bin/sh\n# "), marker...), bytes.Repeat([]byte{'y'}, 70000)...)
		if _, err := fw.Write(binData); err != nil {
			t.Fatal(err)
		}
		_ = zw.Close()
	default:
		t.Fatalf("unsupported test OS %s", osName)
	}
	raw := buf.Bytes()
	sum := sha256.Sum256(raw)
	return raw, hex.EncodeToString(sum[:])
}

func TestExtractRejectsTraversal(t *testing.T) {
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	fw, _ := zw.Create("../escape.txt")
	_, _ = fw.Write([]byte("bad"))
	_ = zw.Close()

	zipPath := filepath.Join(t.TempDir(), "bad.zip")
	if err := os.WriteFile(zipPath, buf.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	if err := extractZipSafe(zipPath, t.TempDir()); err == nil {
		t.Fatal("expected traversal error")
	}

	buf.Reset()
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	_ = tw.WriteHeader(&tar.Header{Name: "../escape.txt", Mode: 0644, Size: 3})
	_, _ = tw.Write([]byte("bad"))
	_ = tw.Close()
	_ = gz.Close()

	tarPath := filepath.Join(t.TempDir(), "bad.tar.gz")
	if err := os.WriteFile(tarPath, buf.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	if err := extractTarGzSafe(tarPath, t.TempDir()); err == nil {
		t.Fatal("expected tar traversal error")
	}
}

func TestIsolatedProfileRealBinaryE2E(t *testing.T) {
	binPath := filepath.Join(t.TempDir(), "respire-installer")
	if runtime.GOOS == "windows" {
		binPath += ".exe"
	}
	buildCmd := exec.Command("go", "build", "-o", binPath, ".")
	if out, err := buildCmd.CombinedOutput(); err != nil {
		t.Fatalf("go build failed: %v\n%s", err, out)
	}

	osName, arch, err := DetectPlatform()
	if err != nil {
		t.Fatal(err)
	}
	v1Bytes, v1Hash := buildTestPayload(t, osName, []byte("V1-PAYLOAD"))
	v2Bytes, v2Hash := buildTestPayload(t, osName, []byte("V2-PAYLOAD"))

	var currentPayload = v1Bytes
	var currentHash = v1Hash
	var currentVersion = "2.0.0"
	var srv *httptest.Server
	srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/installer-manifest.json":
			m := Manifest{
				SchemaVersion: 1,
				Channel:       "stable",
				Version:       currentVersion,
				PublishedAt:   "2026-12-15T00:00:00Z",
				Mirrors: []Mirror{
					{ID: "fast", Prefix: srv.URL + "/fast/"},
				},
				Targets: map[string]Target{
					osName + "-" + arch: {
						URL:    srv.URL + "/payload",
						SHA256: currentHash,
						Size:   int64(len(currentPayload)),
					},
				},
			}
			_ = json.NewEncoder(w).Encode(m)
		case "/fast/" + srv.URL + "/payload":
			if r.Header.Get("Range") == "bytes=0-65535" && len(currentPayload) >= 65536 {
				w.WriteHeader(http.StatusPartialContent)
				_, _ = w.Write(currentPayload[:65536])
				return
			}
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(currentPayload)
		case "/payload":
			w.WriteHeader(http.StatusServiceUnavailable)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	profileRoot := t.TempDir()
	rsrsDir := filepath.Join(profileRoot, ".rsrs")
	if err := os.MkdirAll(rsrsDir, 0700); err != nil {
		t.Fatal(err)
	}
	sentinelFile := filepath.Join(rsrsDir, "keep.txt")
	if err := os.WriteFile(sentinelFile, []byte("user-memory-data"), 0600); err != nil {
		t.Fatal(err)
	}
	clientJSONPath := filepath.Join(rsrsDir, "client.json")
	if err := os.WriteFile(clientJSONPath, []byte("{\"allow_lan\": true}\n"), 0600); err != nil {
		t.Fatal(err)
	}
	installDir := filepath.Join(t.TempDir(), "install")

	runInstaller := func(extraArgs ...string) error {
		args := append([]string{
			"--manifest-url", srv.URL + "/installer-manifest.json",
			"--install-dir", installDir,
			"--silent",
			"--no-launch",
			"--no-shortcuts",
			"--skip-registry",
			"--allow-insecure-local",
		}, extraArgs...)
		cmd := exec.Command(binPath, args...)
		env := make([]string, 0, len(os.Environ())+4)
		for _, kv := range os.Environ() {
			k, _, _ := strings.Cut(kv, "=")
			switch strings.ToUpper(k) {
			case "HOME", "USERPROFILE", "RSRS_DATA_DIR":
				continue
			}
			env = append(env, kv)
		}
		cmd.Env = append(env,
			"HOME="+profileRoot,
			"USERPROFILE="+profileRoot,
			"RSRS_DATA_DIR="+rsrsDir,
		)
		out, err := cmd.CombinedOutput()
		if err != nil {
			t.Logf("installer output: %s", out)
		}
		return err
	}

	// 1. Fresh install v1
	if err := runInstaller(); err != nil {
		t.Fatalf("fresh install failed: %v", err)
	}
	installedBinary := filepath.Join(installDir, "respire")
	switch osName {
	case "windows":
		installedBinary = filepath.Join(installDir, "Respire.exe")
	case "darwin":
		installedBinary = filepath.Join(installDir, "Respire.app", "Contents", "MacOS", "Respire")
	}
	got1, err := os.ReadFile(installedBinary)
	if err != nil || !strings.Contains(string(got1), "V1-PAYLOAD") {
		t.Fatalf("expected V1-PAYLOAD at %s, err=%v", installedBinary, err)
	}
	var clientDoc map[string]any
	if rawClient, cerr := os.ReadFile(clientJSONPath); cerr != nil {
		t.Fatalf("expected client.json present: %v", cerr)
	} else if uerr := json.Unmarshal(rawClient, &clientDoc); uerr != nil {
		t.Fatalf("invalid client.json: %v", uerr)
	} else if clientDoc["allow_lan"] != true || clientDoc["github_mirror"] != srv.URL+"/fast/" {
		t.Fatalf("unexpected client.json contents: %+v", clientDoc)
	}

	// 2. Upgrade to v2
	currentPayload = v2Bytes
	currentHash = v2Hash
	currentVersion = "2.0.1"
	if err := runInstaller(); err != nil {
		t.Fatalf("upgrade install failed: %v", err)
	}
	got2, err := os.ReadFile(installedBinary)
	if err != nil || !strings.Contains(string(got2), "V2-PAYLOAD") {
		t.Fatalf("expected V2-PAYLOAD after upgrade, err=%v", err)
	}

	// 3. Corrupted payload must fail closed without clobbering v2
	currentHash = strings.Repeat("f", 64)
	if err := runInstaller(); err == nil {
		t.Fatal("expected corrupted payload install to fail")
	}
	gotStillV2, err := os.ReadFile(installedBinary)
	if err != nil || !strings.Contains(string(gotStillV2), "V2-PAYLOAD") {
		t.Fatalf("expected V2-PAYLOAD preserved on failed install, err=%v", err)
	}

	// 4. Verify ~/.rsrs untouched and no Paused sentinel created
	keep, err := os.ReadFile(sentinelFile)
	if err != nil || string(keep) != "user-memory-data" {
		t.Fatalf("expected ~/.rsrs/keep.txt untouched, got %q err=%v", string(keep), err)
	}
	if _, err := os.Stat(filepath.Join(rsrsDir, "Paused")); !os.IsNotExist(err) {
		t.Fatalf("unexpected Paused sentinel in %s", rsrsDir)
	}

	// 5. Uninstall removes installed binary and isolated shortcut without touching ~/.rsrs
	if err := runInstaller("--uninstall"); err != nil {
		t.Fatalf("uninstall failed: %v", err)
	}
	if _, err := os.Stat(installedBinary); !os.IsNotExist(err) {
		t.Fatalf("expected installed binary removed, stat err=%v", err)
	}
	if keep2, err := os.ReadFile(sentinelFile); err != nil || string(keep2) != "user-memory-data" {
		t.Fatalf("expected ~/.rsrs/keep.txt untouched after uninstall, got %q err=%v", string(keep2), err)
	}
}
