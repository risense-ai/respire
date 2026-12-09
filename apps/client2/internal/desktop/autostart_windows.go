//go:build windows

package desktop

import (
	"errors"
	"os"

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
