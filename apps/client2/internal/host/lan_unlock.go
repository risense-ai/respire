//go:build linux || windows || (darwin && cgo)

package host

import "context"

// The LAN restart already verified the image and retains takeover exclusion.
func (m *Manager) unlockLanRuntime(ctx context.Context, health HealthInfo) error {
	return m.unlockVerifiedRuntime(ctx, health, nativeRuntimeCredentialStore(ctx), "", false)
}
