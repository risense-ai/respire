package host

import (
	"context"
	"errors"
	"net/http"
	"net/netip"
	"net/url"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

type LibraryDestination = runtimesdk.LocalLibraryDestination

func localRuntimeEndpoint(endpoint string) bool {
	u, err := url.Parse(endpoint)
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Path != "" && u.Path != "/") {
		return false
	}
	addr, err := netip.ParseAddrPort(u.Host)
	return err == nil && addr.Addr().IsLoopback() && addr.Port() != 0
}

func (m *Manager) deferAutomaticUnlock(ctx context.Context, owner HealthInfo) (bool, error) {
	client, err := runtimesdk.NewClient(m.Endpoint, runtimesdk.WithHTTPClient(m.operationHTTPClient()))
	if err != nil {
		return true, err
	}
	health, err := discoverRuntime(ctx, client)
	if err != nil || health == nil {
		return false, err
	}
	if !matchesRuntime(*health, owner) {
		return true, errors.New("Runtime changed before unlock")
	}
	return health.Status == runtimesdk.HealthResponseStatusStarting || slices.Contains(health.Capabilities, "readiness.v1") ||
		slices.Contains(health.Capabilities, "library.migrate.v1"), nil
}

func libraryDestination(health *runtimesdk.HealthResponse) *LibraryDestination {
	if health == nil || health.Status == runtimesdk.HealthResponseStatusStarting ||
		!slices.Contains(health.Capabilities, "readiness.v1") ||
		health.StoreReady == nil || *health.StoreReady || health.Readiness == nil ||
		!health.Readiness.Sync.Valid() ||
		health.DataDir == nil || *health.DataDir == "" || strings.TrimSpace(health.InstanceId) == "" ||
		health.Generation == nil || *health.Generation <= 0 {
		return nil
	}
	state := health.Readiness
	create := state.Local == runtimesdk.RuntimeReadinessLocalUninitialized && state.Migration == runtimesdk.RuntimeReadinessMigrationUnknown &&
		slices.Contains(health.Capabilities, "library.create.v1")
	migrate := state.Local == runtimesdk.RuntimeReadinessLocalLocked && state.Migration == runtimesdk.RuntimeReadinessMigrationRequired &&
		slices.Contains(health.Capabilities, "library.migrate.v1")
	if !create && !migrate {
		return nil
	}
	return &LibraryDestination{InstanceId: health.InstanceId, Generation: *health.Generation, DataDir: *health.DataDir}
}

// Revalidate the exact destination shown at confirmation before the single write.
func (m *Manager) confirmLibrary(ctx context.Context, confirmed LibraryDestination, local runtimesdk.RuntimeReadinessLocal) (*runtimesdk.Client, *runtimesdk.HealthResponse, error) {
	if !localRuntimeEndpoint(m.Endpoint) {
		return nil, nil, errors.New("local Runtime required")
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return nil, nil, err
	}
	target := libraryDestination(health)
	profile, err := m.coreConfigProfile()
	// Desktop displays DOS paths. Preserve the original Runtime spelling on the wire.
	if target != nil && WindowsDOSPath(target.DataDir) == confirmed.DataDir {
		confirmed.DataDir = target.DataDir
	}
	if err != nil || target == nil || health.Readiness.Local != local || *target != confirmed || !samePath(profile, target.DataDir) {
		return nil, nil, errors.New("library destination changed")
	}
	return client, health, nil
}

func (m *Manager) CreateLocalLibrary(ctx context.Context, confirmed LibraryDestination) error {
	client, health, err := m.confirmLibrary(ctx, confirmed, runtimesdk.RuntimeReadinessLocalUninitialized)
	if err != nil {
		return err
	}
	response, err := client.CreateLocalLibrary(ctx, *libraryDestination(health), m.authorizeRuntime)
	if err != nil {
		return err
	}
	if response.StatusCode != http.StatusCreated {
		_, err = sdkJSON(response, nil)
		if err != nil {
			return err
		}
		return errors.New("unexpected library creation status")
	}
	parsed, err := runtimesdk.ParseCreateLocalLibraryResponse(response)
	if err != nil || parsed.JSON201 == nil || !parsed.JSON201.Local.Valid() {
		return errors.New("unconfirmed library creation")
	}
	return nil
}
