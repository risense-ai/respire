//go:build !windows

package desktop

import "github.com/wailsapp/wails/v3/pkg/application"

func (d *desktop) isAutostartEnabled() (bool, error) {
	return d.app.Autostart.IsEnabled()
}

func (d *desktop) setAutostartEnabled(enabled bool) error {
	if enabled {
		return d.app.Autostart.EnableWithOptions(application.AutostartOptions{Arguments: []string{"--tray"}})
	}
	return d.app.Autostart.Disable()
}
