//go:build !windows

package desktop

import (
	"context"
	"errors"

	"github.com/wailsapp/wails/v3/pkg/updater"
)

func cleanupInstallerCache(string) error { return nil }

func (d *desktop) applyWindowsInstaller(context.Context, *updater.Release) error {
	return errors.New("Windows installer updates require Windows")
}
