package desktop

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"time"

	"golang.org/x/mod/semver"
	"respire-client2/internal/host"
)

const minUpdateCheckInterval = time.Hour

type updateSnapshot struct {
	runtime   host.InstalledRuntime
	Latest    string `json:"latest"`
	Available bool   `json:"available"`
	Updating  bool   `json:"updating"`
	Error     string `json:"error,omitempty"`
}

type cachedUpdateCheck struct {
	checked  time.Time
	snapshot updateSnapshot
	running  chan struct{}
}

// Manual, tray and background checks share a cache per channel, including failures.
// A running check has a single owner; waiters never start a second upstream call.
type updateChecks struct {
	mu      sync.Mutex
	now     func() time.Time
	fetch   func(context.Context) updateSnapshot
	entries map[string]cachedUpdateCheck
	// Preserve the legacy stable fields for callers that omit the channel.
	checked  time.Time
	running  chan struct{}
	snapshot updateSnapshot
}

func (u *updateChecks) clock() time.Time {
	if u.now != nil {
		return u.now()
	}
	return time.Now()
}

func updateCheckChannel(channel []string) string {
	if len(channel) > 0 && channel[0] == "dev" {
		return "dev"
	}
	return "stable"
}

// cached is called with mu held. Keep stable's legacy fields synchronized.
func (u *updateChecks) cached(channel string) cachedUpdateCheck {
	if u.entries == nil {
		u.entries = make(map[string]cachedUpdateCheck)
	}
	if channel == "stable" {
		u.entries[channel] = cachedUpdateCheck{u.checked, u.snapshot, u.running}
	}
	return u.entries[channel]
}

func (u *updateChecks) store(channel string, entry cachedUpdateCheck) {
	u.entries[channel] = entry
	if channel == "stable" {
		u.checked, u.snapshot, u.running = entry.checked, entry.snapshot, entry.running
	}
}

func (u *updateChecks) current(channel ...string) updateSnapshot {
	u.mu.Lock()
	defer u.mu.Unlock()
	return u.cached(updateCheckChannel(channel)).snapshot
}

func (u *updateChecks) check(ctx context.Context, fetch func(context.Context) updateSnapshot, channel ...string) (updateSnapshot, error) {
	key := updateCheckChannel(channel)
	for {
		u.mu.Lock()
		entry := u.cached(key)
		if pending := entry.running; pending != nil {
			u.mu.Unlock()
			select {
			case <-ctx.Done():
				return updateSnapshot{}, ctx.Err()
			case <-pending:
				continue
			}
		}
		if entry.snapshot.Updating || !entry.checked.IsZero() && u.clock().Sub(entry.checked) < minUpdateCheckInterval {
			snapshot := entry.snapshot
			u.mu.Unlock()
			return snapshot, nil
		}
		entry.running = make(chan struct{})
		u.store(key, entry)
		u.mu.Unlock()
		snapshot := fetch(ctx)
		u.mu.Lock()
		err := ctx.Err()
		if err == nil {
			entry.snapshot, entry.checked = snapshot, u.clock()
		}
		close(entry.running)
		entry.running = nil
		u.store(key, entry)
		u.mu.Unlock()
		return snapshot, err
	}
}

func (d *desktop) checkUpdates(ctx context.Context) (updateSnapshot, error) {
	channel := d.activeUpdateChannel()
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	fetch := d.fetchUpdateSnapshot
	if d.updates.fetch != nil {
		fetch = d.updates.fetch
	}
	return d.updates.check(ctx, func(ctx context.Context) updateSnapshot {
		snapshot := fetch(ctx)
		if d.activeUpdateChannel() != channel {
			cancel()
		}
		return snapshot
	}, channel)
}

func (d *desktop) activeUpdateChannel() string {
	if d.m != nil && d.m.Preferences().ClientChannel == "dev" {
		return "dev"
	}
	return "stable"
}

func (d *desktop) fetchUpdateSnapshot(ctx context.Context) updateSnapshot {
	var failures []string
	if err := d.refreshClient(ctx); err != nil {
		failures = append(failures, err.Error())
	}
	d.mu.Lock()
	client := d.clientVersion
	d.mu.Unlock()
	_, runtime, runtimeErr := d.m.LatestRuntime(ctx)
	runtimeTarget := host.InstalledRuntime{Version: runtime.RuntimeVersion, SHA256: runtime.BinaryHash}
	runtimeAvailable := false
	if runtimeErr == nil {
		runtimeCurrent, err := d.m.RuntimeIsCurrent(ctx, runtimeTarget)
		runtimeErr = err
		if runtimeErr == nil && !runtimeCurrent {
			if _, _, healthErr := d.m.Health(ctx); host.IsUnavailable(healthErr) {
				if installed, instErr := d.m.Installed(); instErr == nil {
					runtimeAvailable = !installedRuntimeSatisfies(installed, runtimeTarget)
				} else {
					failures = append(failures, instErr.Error())
				}
			} else {
				runtimeAvailable = true
			}
		}
	}
	if runtimeErr != nil {
		failures = append(failures, runtimeErr.Error())
	}
	_, cli, cliErr := d.m.LatestCLIBuild(ctx)
	cliCurrent := false
	if cliErr == nil {
		cliCurrent, cliErr = d.m.CLIIsCurrent(ctx, cli)
	}
	if cliErr != nil {
		failures = append(failures, cliErr.Error())
	}
	available := client != "" || runtimeAvailable || (cliErr == nil && !cliCurrent)
	return updateSnapshot{
		runtime:   runtimeTarget,
		Latest:    fmt.Sprintf("Client2 %s / Runtime %s / CLI %s", displayVersion(client, version), displayVersion(runtime.RuntimeVersion, "—"), displayVersion(cli.Version, "—")),
		Available: available,
		Error:     strings.Join(failures, "; "),
	}
}

func installedRuntimeSatisfies(installed, target host.InstalledRuntime) bool {
	if target.Version == "" {
		return true
	}
	if installed.Version == target.Version && installed.SHA256 == target.SHA256 {
		return true
	}
	return semver.IsValid("v"+installed.Version) && semver.IsValid("v"+target.Version) &&
		semver.Compare("v"+installed.Version, "v"+target.Version) > 0
}

func displayVersion(value, fallback string) string {
	if value == "" {
		return fallback
	}
	return value
}

// checkClient keeps legacy bridge and tray callers on the same check policy.
func (d *desktop) checkClient(download bool) error {
	ctx := context.Background()
	if _, err := d.checkUpdates(ctx); err != nil {
		return err
	}
	if download {
		return d.applyUpdates(ctx)
	}
	return nil
}
