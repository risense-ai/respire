//go:build windows

package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"strings"

	"github.com/wailsapp/wails/v3/pkg/application"
	"golang.org/x/sys/windows/registry"
)

const (
	autostartRunKey             = `Software\Microsoft\Windows\CurrentVersion\Run`
	autostartStartupApprovedKey = `Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run`
	autostartValueName          = "respire"
)

func (d *desktop) isAutostartEnabled() (bool, error) {
	enabled, err := d.app.Autostart.IsEnabled()
	if err != nil || !enabled {
		return enabled, err
	}
	key, err := registry.OpenKey(registry.CURRENT_USER, autostartStartupApprovedKey, registry.QUERY_VALUE)
	if errors.Is(err, registry.ErrNotExist) {
		return true, nil
	}
	if err != nil {
		return false, err
	}
	defer key.Close()
	value, _, err := key.GetBinaryValue(autostartValueName)
	if errors.Is(err, registry.ErrNotExist) {
		return true, nil
	}
	if err != nil {
		return false, err
	}
	return !startupApprovedBlocked(value), nil
}

func (d *desktop) setAutostartEnabled(enabled bool) error {
	if !enabled {
		return d.app.Autostart.Disable()
	}
	if err := d.app.Autostart.EnableWithOptions(application.AutostartOptions{Arguments: []string{"--tray"}}); err != nil {
		return err
	}
	return clearStartupApproved()
}

func startupApprovedBlocked(value []byte) bool {
	return len(value) > 0 && value[0]&1 == 1
}

func clearStartupApproved() error {
	key, err := registry.OpenKey(registry.CURRENT_USER, autostartStartupApprovedKey, registry.SET_VALUE)
	if errors.Is(err, registry.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	defer key.Close()
	if err := key.DeleteValue(autostartValueName); err != nil && !errors.Is(err, registry.ErrNotExist) {
		return err
	}
	return nil
}

func healStaleAutostart(exe string) error {
	if os.Getenv("RSRS_INSTANCE_ID") != "" {
		return nil
	}
	key, err := registry.OpenKey(registry.CURRENT_USER, autostartRunKey, registry.QUERY_VALUE|registry.SET_VALUE)
	if errors.Is(err, registry.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	defer key.Close()
	command, _, err := key.GetStringValue(autostartValueName)
	if errors.Is(err, registry.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	repaired, ok := repairedAutostartCommand(command, exe)
	if !ok {
		return nil
	}
	return key.SetStringValue(autostartValueName, repaired)
}

func repairedAutostartCommand(command, exe string) (string, bool) {
	recorded, args := splitAutostartCommand(command)
	if recorded == "" || strings.EqualFold(filepath.Clean(recorded), filepath.Clean(exe)) {
		return "", false
	}
	if !isRespireExecutable(recorded) {
		return "", false
	}
	if _, err := os.Stat(recorded); !errors.Is(err, os.ErrNotExist) {
		return "", false
	}
	args = strings.TrimSpace(args)
	if args == "" {
		args = "--tray"
	}
	return `"` + exe + `" ` + args, true
}

func splitAutostartCommand(command string) (string, string) {
	command = strings.TrimSpace(command)
	if command == "" {
		return "", ""
	}
	if command[0] == '"' {
		if end := strings.IndexByte(command[1:], '"'); end >= 0 {
			return command[1 : 1+end], strings.TrimSpace(command[2+end:])
		}
		return command[1:], ""
	}
	if end := strings.IndexAny(command, " \t"); end >= 0 {
		return command[:end], strings.TrimSpace(command[end:])
	}
	return command, ""
}

func isRespireExecutable(path string) bool {
	name := strings.ToLower(filepath.Base(path))
	return strings.HasPrefix(name, "respire") && strings.HasSuffix(name, ".exe")
}
