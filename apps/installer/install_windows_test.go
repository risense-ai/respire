//go:build windows

package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestCreateShortcutAndWindowsInstallUninstall(t *testing.T) {
	srcDir := t.TempDir()
	payload := filepath.Join(srcDir, "payload.exe")
	if err := os.WriteFile(payload, []byte("MZ-test-binary"), 0755); err != nil {
		t.Fatal(err)
	}

	installDir := filepath.Join(t.TempDir(), "install")
	shortcutsDir := filepath.Join(t.TempDir(), "shortcuts")
	opts := InstallOptions{
		InstallDir:   installDir,
		ShortcutsDir: shortcutsDir,
		SkipRegistry: true,
		Version:      "2.0.0",
	}

	res, err := InstallPayload(payload, opts)
	if err != nil {
		t.Fatalf("InstallPayload failed: %v", err)
	}
	if _, err := os.Stat(res.InstalledPath); err != nil {
		t.Fatalf("expected installed exe at %s: %v", res.InstalledPath, err)
	}
	lnk := filepath.Join(shortcutsDir, "Respire.lnk")
	if _, err := os.Stat(lnk); err != nil {
		t.Fatalf("expected shortcut at %s: %v", lnk, err)
	}

	if err := UninstallApp(opts); err != nil {
		t.Fatalf("UninstallApp failed: %v", err)
	}
	if _, err := os.Stat(res.InstalledPath); !os.IsNotExist(err) {
		t.Fatalf("expected exe removed, stat err=%v", err)
	}
	if _, err := os.Stat(lnk); !os.IsNotExist(err) {
		t.Fatalf("expected shortcut removed, stat err=%v", err)
	}
}
