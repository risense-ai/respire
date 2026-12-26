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

// Manual, tray and background checks share one cache, including failed checks.
// A running check has a single owner; waiters never start a second upstream call.
type updateChecks struct {
	mu       sync.Mutex
	now      func() time.Time
	fetch    func(context.Context) updateSnapshot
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

func (u *updateChecks) current() updateSnapshot {
	u.mu.Lock()
	defer u.mu.Unlock()
	return u.snapshot
}

func (u *updateChecks) check(ctx context.Context, fetch func(context.Context) updateSnapshot) (updateSnapshot, error) {
	for {
		u.mu.Lock()
		if pending := u.running; pending != nil {
			u.mu.Unlock()
			select {
			case <-ctx.Done():
				return updateSnapshot{}, ctx.Err()
			case <-pending:
				continue
			}
		}
		if u.snapshot.Updating || !u.checked.IsZero() && u.clock().Sub(u.checked) < minUpdateCheckInterval {
			snapshot := u.snapshot
			u.mu.Unlock()
			return snapshot, nil
		}
		u.running = make(chan struct{})
		u.mu.Unlock()
		if u.fetch != nil {
			fetch = u.fetch
		}
		snapshot := fetch(ctx)
		u.mu.Lock()
		err := ctx.Err()
		if err == nil {
			u.snapshot, u.checked = snapshot, u.clock()
		}
		close(u.running)
		u.running = nil
		u.mu.Unlock()
		return snapshot, err
	}
}

func (d *desktop) checkUpdates(ctx context.Context) (updateSnapshot, error) {
	return d.updates.check(ctx, d.fetchUpdateSnapshot)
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
