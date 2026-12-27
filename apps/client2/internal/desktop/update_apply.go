package desktop

import (
	"context"
	"errors"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

// A complete check finishes before an apply can own the snapshot. Checks during
// installation return that snapshot, and another apply cannot replace its owner.
func (u *updateChecks) apply(ctx context.Context, install func(context.Context) (bool, error), channel ...string) error {
	key := updateCheckChannel(channel)
	for {
		u.mu.Lock()
		entry := u.cached(key)
		if pending := entry.running; pending != nil {
			u.mu.Unlock()
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-pending:
				continue
			}
		}
		if entry.snapshot.Updating {
			u.mu.Unlock()
			return errors.New("update already running")
		}
		entry.snapshot.Updating = true
		u.store(key, entry)
		u.mu.Unlock()
		pending, err := install(ctx)
		u.mu.Lock()
		entry.snapshot.Updating = false
		entry.snapshot.Available = pending || err != nil
		entry.snapshot.Error = ""
		if err != nil {
			entry.snapshot.Error = err.Error()
		}
		u.store(key, entry)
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
	channel := d.activeUpdateChannel()
	return d.updates.apply(ctx, func(ctx context.Context) (bool, error) {
		// Channel caches share one Wails updater and its pending release.
		if !d.updateMu.TryLock() {
			return true, errors.New("update already running")
		}
		defer d.updateMu.Unlock()
		d.notifyUIStream()
		snap := d.updates.current(channel)
		target := snap.runtime
		d.mu.Lock()
		clientPending := d.clientVersion != "" && d.clientSource == channel
		release := d.clientRelease
		d.mu.Unlock()
		installerUpdate := clientPending && isWindowsInstallerRelease(release)
		if target.Version == "" && !clientPending && !snap.Available {
			return true, errors.New("check for updates before applying")
		}
		if target.Version != "" {
			if _, _, healthErr := d.m.Health(ctx); host.IsUnavailable(healthErr) {
				if installed, instErr := d.m.Installed(); instErr == nil &&
					installedRuntimeSatisfies(installed, target) {
					target = host.InstalledRuntime{}
				}
			}
		}
		runtimePending, err := stageUpdates(ctx, d.m, d.app.Updater, target, clientPending && !installerUpdate)
		if err != nil {
			return true, err
		}
		if installerUpdate {
			if runtimePending || d.m.HasActiveOperations() || d.m.TaskSnapshot().Busy {
				return true, nil
			}
			d.mu.Lock()
			stillPending := d.clientVersion != "" && d.clientSource == channel && d.clientRelease == release
			d.mu.Unlock()
			if !stillPending {
				return true, nil
			}
			return true, d.applyWindowsInstaller(ctx, release)
		}
		d.mu.Lock()
		clientReady := d.app.Updater.State() == updater.StateReady && d.clientSource == channel && d.clientVersion != ""
		d.mu.Unlock()
		if !runtimePending && clientReady && d.canRestartClient() {
			return true, d.restartClient()
		}
		return runtimePending || clientReady, nil
	}, channel)
}
