package desktop

import (
	"context"
	"errors"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

// A complete check finishes before an apply can own the snapshot. Checks during
// installation return that snapshot, and another apply cannot replace its owner.
func (u *updateChecks) apply(ctx context.Context, install func(context.Context) (bool, error)) error {
	for {
		u.mu.Lock()
		if pending := u.running; pending != nil {
			u.mu.Unlock()
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-pending:
				continue
			}
		}
		if u.snapshot.Updating {
			u.mu.Unlock()
			return errors.New("update already running")
		}
		u.snapshot.Updating = true
		u.mu.Unlock()
		pending, err := install(ctx)
		u.mu.Lock()
		u.snapshot.Updating = false
		u.snapshot.Available = pending || err != nil
		u.snapshot.Error = ""
		if err != nil {
			u.snapshot.Error = err.Error()
		}
		u.mu.Unlock()
		return err
	}
}

type componentInstaller interface {
	InstallRuntime(bool, bool) error
	InstallCLI(context.Context) error
	RuntimeIsCurrent(context.Context, host.InstalledRuntime) (bool, error)
}

type clientInstaller interface {
	State() updater.State
	DownloadAndInstall(context.Context) error
}

// stageUpdates returns whether Runtime activation remains pending. A nil install
// error alone is insufficient: automatic activation can deliberately defer.
func stageUpdates(ctx context.Context, components componentInstaller, client clientInstaller, target host.InstalledRuntime, clientPending bool) (bool, error) {
	current := true
	if target.Version != "" {
		var err error
		current, err = components.RuntimeIsCurrent(ctx, target)
		if err != nil {
			return true, err
		}
		if !current {
			if err := components.InstallRuntime(true, true); err != nil {
				return true, err
			}
			current, err = components.RuntimeIsCurrent(ctx, target)
			if err != nil {
				return true, err
			}
		}
	}
	if err := components.InstallCLI(ctx); err != nil {
		return true, err
	}
	if clientPending && (client.State() == updater.StateAvailable || client.State() == updater.StateError) {
		if err := client.DownloadAndInstall(ctx); err != nil {
			return true, err
		}
	}
	return !current, nil
}

func (d *desktop) applyUpdates(ctx context.Context) error {
	defer d.notifyUIStream()
	return d.updates.apply(ctx, func(ctx context.Context) (bool, error) {
		d.notifyUIStream()
		snap := d.updates.current()
		target := snap.runtime
		d.mu.Lock()
		clientPending := d.clientVersion != ""
		d.mu.Unlock()
		if target.Version == "" && !clientPending && !snap.Available {
			return true, errors.New("check for updates before applying")
		}
		if target.Version != "" {
			if _, _, healthErr := d.m.Health(ctx); host.IsUnavailable(healthErr) {
				if installed, instErr := d.m.Installed(); instErr == nil &&
					installed.Version == target.Version && installed.SHA256 == target.SHA256 {
					target = host.InstalledRuntime{}
				}
			}
		}
		runtimePending, err := stageUpdates(ctx, d.m, d.app.Updater, target, clientPending)
		if err != nil {
			return true, err
		}
		if !runtimePending && d.app.Updater.State() == updater.StateReady && d.canRestartClient() {
			return true, d.restartClient()
		}
		return runtimePending || d.app.Updater.State() == updater.StateReady, nil
	})
}
