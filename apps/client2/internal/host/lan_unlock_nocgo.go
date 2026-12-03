//go:build darwin && !cgo

package host

import "context"

func (m *Manager) unlockLanRuntime(ctx context.Context, health HealthInfo) error {
	return m.unlockAccountRuntime(ctx, health)
}
