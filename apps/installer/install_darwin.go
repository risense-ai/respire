//go:build darwin

package main

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

func DefaultInstallDir() (string, error) {
	return "/Applications", nil
}

func InstallPayload(payloadPath string, opts InstallOptions) (InstallResult, error) {
	installDir := opts.InstallDir
	if installDir == "" {
		var err error
		installDir, err = DefaultInstallDir()
		if err != nil {
			return InstallResult{}, err
		}
	}
	if err := os.MkdirAll(installDir, 0755); err != nil {
		return InstallResult{}, err
	}

	stageDir, err := os.MkdirTemp(installDir, ".respire-darwin-stage-*")
	if err != nil {
		return InstallResult{}, err
	}
	defer os.RemoveAll(stageDir)

	if err := extractZipSafe(payloadPath, stageDir); err != nil {
		return InstallResult{}, err
	}
	appSrc, err := findAppBundle(stageDir)
	if err != nil {
		return InstallResult{}, err
	}

	dstApp := filepath.Join(installDir, "Respire.app")
	backupApp := filepath.Join(installDir, fmt.Sprintf(".Respire.app.old.%d", os.Getpid()))
	hadOld := false
	if _, err := os.Stat(dstApp); err == nil {
		if err := os.Rename(dstApp, backupApp); err != nil {
			return InstallResult{}, err
		}
		hadOld = true
	}
	if err := os.Rename(appSrc, dstApp); err != nil {
		if hadOld {
			if rerr := os.Rename(backupApp, dstApp); rerr != nil {
				return InstallResult{}, errors.Join(err, rerr)
			}
		}
		return InstallResult{}, err
	}
	if hadOld {
		_ = os.RemoveAll(backupApp)
	}
	return InstallResult{InstalledPath: dstApp, LaunchPath: dstApp}, nil
}

func findAppBundle(root string) (string, error) {
	entries, err := os.ReadDir(root)
	if err != nil {
		return "", err
	}
	for _, entry := range entries {
		if entry.IsDir() && strings.EqualFold(entry.Name(), "Respire.app") {
			return filepath.Join(root, entry.Name()), nil
		}
	}
	return "", errors.New("Respire.app not found in macOS archive")
}

func LaunchInstalled(res InstallResult) error {
	return exec.Command("open", res.LaunchPath).Start()
}

func UninstallApp(opts InstallOptions) error {
	installDir := opts.InstallDir
	if installDir == "" {
		var err error
		installDir, err = DefaultInstallDir()
		if err != nil {
			return err
		}
	}
	return os.RemoveAll(filepath.Join(installDir, "Respire.app"))
}
