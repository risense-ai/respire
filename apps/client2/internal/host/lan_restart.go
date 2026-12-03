package host

import (
	"context"
	"errors"
	"time"
)

// Use the locked Stop/Start implementation: the caller retains takeover ownership.
func (m *Manager) restartLanRuntime(ctx, recovery context.Context, previous HealthInfo, edit deviceConfigEdit, enabled bool) (health HealthInfo, err error) {
	defer func() {
		if err == nil {
			return
		}
		if recovery.Err() != nil {
			fresh, release, acquireErr := m.lockLanTakeover(context.WithoutCancel(ctx))
			if acquireErr != nil {
				err = errors.Join(err, acquireErr)
				return
			}
			recovery = fresh
			defer func() { err = errors.Join(err, release()) }()
		}
		cleanup, cancel := context.WithTimeout(recovery, 130*time.Second)
		defer cancel()
		if restoreErr := edit.restore(cleanup); restoreErr != nil {
			err = errors.Join(err, restoreErr)
			return
		}
		active, _, probeErr := m.Health(cleanup)
		if probeErr == nil {
			if active.InstanceID == previous.InstanceID && active.LanEnabled == previous.LanEnabled {
				return
			}
			if !samePath(active.InstallationRoot, m.DataRoot) || !m.Owns(active.Exe) {
				err = errors.Join(err, errors.New("Cannot restore LAN mode: Runtime ownership changed"))
				return
			}
			if stopErr := m.stopOwnedDetached(cleanup, active); stopErr != nil {
				err = errors.Join(err, stopErr)
				return
			}
		} else if !IsUnavailable(probeErr) {
			err = errors.Join(err, probeErr)
			return
		}
		_, restoreErr := m.startLanRuntime(cleanup, &previous.LanEnabled)
		err = errors.Join(err, restoreErr)
	}()
	if err = m.stopOwnedDetached(ctx, previous); err != nil {
		return health, err
	}
	return m.startLanRuntime(ctx, &enabled)
}

func (m *Manager) startLanRuntime(ctx context.Context, mode *bool) (HealthInfo, error) {
	info, err := m.Installed()
	if err != nil {
		return HealthInfo{}, err
	}
	startup, cancel := context.WithTimeout(ctx, 90*time.Second)
	defer cancel()
	health, err := m.startDetachedLAN(startup, info, func(active HealthInfo) error {
		if active.LanEnabled != *mode {
			return errors.New("Runtime LAN mode does not match the requested mode")
		}
		return nil
	}, mode)
	if err != nil {
		return HealthInfo{}, err
	}
	if err := m.unlockIfNeededUsing(startup, health, m.unlockLanRuntime); err != nil {
		return HealthInfo{}, err
	}
	active, _, err := m.Health(startup)
	if err == nil && (active.InstanceID != health.InstanceID || active.LanEnabled != *mode || !samePath(active.InstallationRoot, m.DataRoot)) {
		err = errors.New("Runtime identity or LAN mode changed during restart")
	}
	return active, err
}

// Production uses Runtime's existing takeover exclusion protocol, without Go database access.
func (m *Manager) lockLanTakeover(ctx context.Context) (context.Context, func() error, error) {
	if err := ctx.Err(); err != nil {
		return nil, nil, err
	}
	if err := m.requireTakeoverProfile(); err != nil {
		return nil, nil, err
	}
	if m.hostAuthority != nil || m.startupControl == nil {
		lock, err := m.lockRuntimeTakeover(ctx)
		if err != nil {
			return nil, nil, err
		}
		return context.WithoutCancel(ctx), lock.Close, nil
	}
	info, err := m.Installed()
	if err != nil {
		return nil, nil, err
	}
	lifetime, cancel := context.WithTimeout(context.WithoutCancel(ctx), 85*time.Second)
	guard, err := m.startupControl(lifetime, info)
	if err != nil {
		cancel()
		return nil, nil, err
	}
	return guard.workCtx, func() error {
		defer cancel()
		_, err := guard.Finish(nil)
		return errors.Join(err, guard.Close())
	}, nil
}
