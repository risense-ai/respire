package host

import (
	"context"
	"errors"
	"os"

	"golang.org/x/mod/semver"
)

// BootstrapPromotion summarizes what EnsureEmbeddedBootstrap verified or promoted.
type BootstrapPromotion struct {
	Found            bool   `json:"found"`
	CLIPromoted      bool   `json:"cliPromoted"`
	CLIVersion       string `json:"cliVersion,omitempty"`
	RuntimePromoted  bool   `json:"runtimePromoted"`
	RuntimeVersion   string `json:"runtimeVersion,omitempty"`
	KeptNewerRuntime bool   `json:"keptNewerRuntime"`
}

// EnsureEmbeddedBootstrap verifies any embedded CLI + Runtime payload next to
// the desktop binary and promotes it into DataRoot when missing or older than
// the bundled baseline. Higher hot-updated versions are always preserved.
func (m *Manager) EnsureEmbeddedBootstrap(ctx context.Context) (BootstrapPromotion, error) {
	var result BootstrapPromotion
	payload, err := readBootstrapPayload()
	if err != nil {
		if errors.Is(err, errBootstrapAbsent) {
			return result, nil
		}
		return result, err
	}
	result.Found = true
	result.CLIVersion = payload.Manifest.CLI.Version
	result.RuntimeVersion = payload.Manifest.Runtime.Version

	m.cliInstallMu.Lock()
	reuseCLI, cliErr := m.canReuseFrontendCLI(ctx, payload.Manifest.CLI.Version, payload.Manifest.CLI.SHA256)
	if cliErr == nil && !reuseCLI {
		cliErr = m.installBootstrapCLI(ctx, &payload)
		if cliErr == nil {
			result.CLIPromoted = true
		}
	}
	m.cliInstallMu.Unlock()
	if cliErr != nil {
		return result, cliErr
	}

	current, installedErr := m.Installed()
	needsRuntime := false
	switch {
	case errors.Is(installedErr, os.ErrNotExist):
		needsRuntime = true
	case installedErr != nil:
		return result, installedErr
	case semver.Compare("v"+current.Version, "v"+payload.Metadata.RuntimeVersion) < 0:
		needsRuntime = true
	case semver.Compare("v"+current.Version, "v"+payload.Metadata.RuntimeVersion) > 0:
		result.KeptNewerRuntime = true
	}
	if !needsRuntime {
		return result, nil
	}

	lock, err := m.lockRuntime(ctx)
	if err != nil {
		return result, err
	}
	defer lock.Close()

	// Re-read under lock so a concurrent online upgrade is never downgraded.
	current, installedErr = m.Installed()
	switch {
	case errors.Is(installedErr, os.ErrNotExist):
	case installedErr != nil:
		return result, installedErr
	case semver.Compare("v"+current.Version, "v"+payload.Metadata.RuntimeVersion) >= 0:
		if semver.Compare("v"+current.Version, "v"+payload.Metadata.RuntimeVersion) > 0 {
			result.KeptNewerRuntime = true
		}
		return result, nil
	}

	if err := m.publishRuntime(payload.Metadata, stageBootstrapRuntime(payload.Dir), false); err != nil {
		return result, err
	}
	selected := InstalledRuntime{Version: payload.Metadata.RuntimeVersion, SHA256: payload.Metadata.BinaryHash}
	if err := m.selectRuntime(selected); err != nil {
		return result, err
	}
	result.RuntimePromoted = true
	return result, nil
}
