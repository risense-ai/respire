//go:build linux

package main

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
)

func DefaultInstallDir() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".local", "bin"), nil
}

func defaultApplicationsDir() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".local", "share", "applications"), nil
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
	stageDir, err := os.MkdirTemp("", "respire-linux-stage-*")
	if err != nil {
		return InstallResult{}, err
	}
	defer os.RemoveAll(stageDir)

	if err := extractTarGzSafe(payloadPath, stageDir); err != nil {
		return InstallResult{}, err
	}
	binSrc, err := findLinuxBinary(stageDir)
	if err != nil {
		return InstallResult{}, err
	}

	dstBin := filepath.Join(installDir, "respire")
	var desktopPath string
	var prevDesktop []byte
	var hadPrevDesktop bool
	if !opts.NoShortcuts {
		appsDir := opts.ApplicationsDir
		if appsDir == "" {
			appsDir, err = defaultApplicationsDir()
			if err != nil {
				return InstallResult{}, err
			}
		}
		desktopPath = filepath.Join(appsDir, "respire.desktop")
		prev, rerr := os.ReadFile(desktopPath)
		if rerr == nil {
			prevDesktop = prev
			hadPrevDesktop = true
		} else if !errors.Is(rerr, os.ErrNotExist) {
			return InstallResult{}, rerr
		}
		if err := writeDesktopEntry(appsDir, dstBin); err != nil {
			return InstallResult{}, err
		}
	}
	if err := copyFileAtomic(binSrc, dstBin, 0755); err != nil {
		if desktopPath != "" {
			var rbErr error
			if hadPrevDesktop {
				rbErr = writeFileAtomic(desktopPath, prevDesktop, 0644)
			} else {
				rbErr = os.Remove(desktopPath)
			}
			if rbErr != nil {
				return InstallResult{}, errors.Join(err, rbErr)
			}
		}
		return InstallResult{}, err
	}
	return InstallResult{InstalledPath: dstBin, LaunchPath: dstBin}, nil
}

func findLinuxBinary(root string) (string, error) {
	var found string
	err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		name := d.Name()
		if name == "respire" || name == "Respire" {
			found = path
			return filepath.SkipAll
		}
		if found == "" {
			if info, ierr := d.Info(); ierr == nil && info.Mode()&0111 != 0 {
				found = path
			}
		}
		return nil
	})
	if err != nil {
		return "", err
	}
	if found == "" {
		return "", errors.New("respire binary not found in Linux archive")
	}
	return found, nil
}

func writeDesktopEntry(appsDir, binPath string) error {
	entry := fmt.Sprintf(`[Desktop Entry]
Type=Application
Name=Respire
Exec=%s
Terminal=false
Categories=Utility;
`, binPath)
	return writeFileAtomic(filepath.Join(appsDir, "respire.desktop"), []byte(entry), 0644)
}

func LaunchInstalled(res InstallResult) error {
	return exec.Command(res.LaunchPath).Start()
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
	_ = os.Remove(filepath.Join(installDir, "respire"))
	appsDir := opts.ApplicationsDir
	if appsDir == "" {
		appsDir, _ = defaultApplicationsDir()
	}
	if appsDir != "" {
		_ = os.Remove(filepath.Join(appsDir, "respire.desktop"))
	}
	return nil
}
