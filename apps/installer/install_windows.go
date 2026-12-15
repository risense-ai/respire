//go:build windows

package main

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/go-ole/go-ole"
	"github.com/go-ole/go-ole/oleutil"
	"golang.org/x/sys/windows/registry"
)

const windowsUninstallKey = `Software\Microsoft\Windows\CurrentVersion\Uninstall\Respire`

func createShortcut(lnkPath, targetPath, workDir string) error {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	if err := ole.CoInitializeEx(0, ole.COINIT_APARTMENTTHREADED); err != nil {
		if oleErr, ok := err.(*ole.OleError); !ok || (oleErr.Code() != 0 && oleErr.Code() != 1 && oleErr.Code() != 0x80010106) {
			return err
		}
	} else {
		defer ole.CoUninitialize()
	}

	unknown, err := oleutil.CreateObject("WScript.Shell")
	if err != nil {
		return err
	}
	defer unknown.Release()

	shell, err := unknown.QueryInterface(ole.IID_IDispatch)
	if err != nil {
		return err
	}
	defer shell.Release()

	cs, err := oleutil.CallMethod(shell, "CreateShortcut", lnkPath)
	if err != nil {
		return err
	}
	shortcut := cs.ToIDispatch()
	defer shortcut.Release()

	if _, err := oleutil.PutProperty(shortcut, "TargetPath", targetPath); err != nil {
		return err
	}
	if _, err := oleutil.PutProperty(shortcut, "WorkingDirectory", workDir); err != nil {
		return err
	}
	_, err = oleutil.CallMethod(shortcut, "Save")
	return err
}

func DefaultInstallDir() (string, error) {
	if base := os.Getenv("LocalAppData"); base != "" {
		return filepath.Join(base, "Respire"), nil
	}
	cacheDir, err := os.UserCacheDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(cacheDir, "Respire"), nil
}

func defaultShortcutsDir() (string, error) {
	appData := os.Getenv("AppData")
	if appData == "" {
		cfg, err := os.UserConfigDir()
		if err != nil {
			return "", err
		}
		appData = cfg
	}
	return filepath.Join(appData, "Microsoft", "Windows", "Start Menu", "Programs"), nil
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
	dstExe := filepath.Join(installDir, "Respire.exe")
	if err := copyFileAtomic(payloadPath, dstExe, 0755); err != nil {
		// If Respire.exe is locked by a running process, move it to a unique backup and retry.
		if _, serr := os.Stat(dstExe); serr == nil {
			backupExe := filepath.Join(installDir, fmt.Sprintf(".Respire.exe.old.%d.%d", os.Getpid(), time.Now().UnixNano()))
			if rerr := os.Rename(dstExe, backupExe); rerr == nil {
				if cerr := copyFileAtomic(payloadPath, dstExe, 0755); cerr != nil {
					if restoreErr := os.Rename(backupExe, dstExe); restoreErr != nil {
						return InstallResult{}, errors.Join(cerr, restoreErr)
					}
					return InstallResult{}, cerr
				}
				_ = os.Remove(backupExe)
				err = nil
			}
		}
		if err != nil {
			return InstallResult{}, err
		}
	}

	if !opts.NoShortcuts {
		shortcutsDir := opts.ShortcutsDir
		if shortcutsDir == "" {
			var err error
			shortcutsDir, err = defaultShortcutsDir()
			if err != nil {
				return InstallResult{}, err
			}
		}
		if err := os.MkdirAll(shortcutsDir, 0755); err != nil {
			return InstallResult{}, err
		}
		if err := createShortcut(filepath.Join(shortcutsDir, "Respire.lnk"), dstExe, installDir); err != nil {
			return InstallResult{}, err
		}
	}

	if !opts.SkipRegistry {
		if selfExe, err := os.Executable(); err == nil {
			_ = copyFileAtomic(selfExe, filepath.Join(installDir, "Respire-Setup.exe"), 0755)
			_ = registerUninstallEntry(installDir, filepath.Join(installDir, "Respire-Setup.exe"), opts.Version)
		}
	}

	return InstallResult{InstalledPath: dstExe, LaunchPath: dstExe}, nil
}

func registerUninstallEntry(installDir, setupExe, version string) error {
	key, _, err := registry.CreateKey(registry.CURRENT_USER, windowsUninstallKey, registry.SET_VALUE)
	if err != nil {
		return err
	}
	defer key.Close()
	if version == "" {
		version = "2.0.0"
	}
	_ = key.SetStringValue("DisplayName", "Respire")
	_ = key.SetStringValue("DisplayVersion", version)
	_ = key.SetStringValue("Publisher", "Risense AI")
	_ = key.SetStringValue("InstallLocation", installDir)
	_ = key.SetStringValue("UninstallString", fmt.Sprintf(`"%s" --uninstall --install-dir "%s"`, setupExe, installDir))
	_ = key.SetDWordValue("NoModify", 1)
	_ = key.SetDWordValue("NoRepair", 1)
	return nil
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
	_ = os.Remove(filepath.Join(installDir, "Respire.exe"))
	_ = os.Remove(filepath.Join(installDir, "Respire.exe.old"))
	_ = os.Remove(filepath.Join(installDir, "Respire-Setup.exe"))

	regOwned := uninstallRegistryOwnedBy(installDir)
	if !opts.NoShortcuts && (opts.ShortcutsDir != "" || regOwned || isDefaultInstallDir(installDir)) {
		shortcutsDir := opts.ShortcutsDir
		if shortcutsDir == "" {
			shortcutsDir, _ = defaultShortcutsDir()
		}
		if shortcutsDir != "" {
			_ = os.Remove(filepath.Join(shortcutsDir, "Respire.lnk"))
		}
	}
	if !opts.SkipRegistry && regOwned {
		err := registry.DeleteKey(registry.CURRENT_USER, windowsUninstallKey)
		if err != nil && !errors.Is(err, registry.ErrNotExist) {
			return err
		}
	}
	return nil
}

func isDefaultInstallDir(installDir string) bool {
	defDir, err := DefaultInstallDir()
	if err != nil {
		return false
	}
	return strings.EqualFold(filepath.Clean(installDir), filepath.Clean(defDir))
}

func uninstallRegistryOwnedBy(installDir string) bool {
	key, err := registry.OpenKey(registry.CURRENT_USER, windowsUninstallKey, registry.QUERY_VALUE)
	if err != nil {
		return false
	}
	defer key.Close()
	loc, _, err := key.GetStringValue("InstallLocation")
	if err != nil || loc == "" {
		return false
	}
	return strings.EqualFold(filepath.Clean(loc), filepath.Clean(installDir))
}


