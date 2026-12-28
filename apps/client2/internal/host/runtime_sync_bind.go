package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/url"
	"slices"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

// Desktop confirmation only. Runtime owns binding, initial pull and queue admission.
type syncBindingTarget struct {
	LibraryDestination
	AccountID     string `json:"account_id"`
	SyncAccountID string `json:"sync_account_id"`
	User          string `json:"user"`
	Server        string `json:"server"`
	SpaceID       string `json:"space_id"`
}

func bindingServerAddress(address string) bool {
	u, err := url.Parse(address)
	return err == nil && (u.Scheme == "https" || u.Scheme == "http") && u.Hostname() != "" &&
		u.User == nil && u.RawQuery == "" && u.Fragment == ""
}

func offersSyncBinding(h *runtimesdk.HealthResponse) bool {
	return h != nil && h.Status == runtimesdk.HealthResponseStatusReady && h.StoreReady != nil && *h.StoreReady &&
		h.Readiness != nil && h.Readiness.Local == runtimesdk.RuntimeReadinessLocalReady &&
		h.Readiness.Migration == runtimesdk.RuntimeReadinessMigrationNone && h.Readiness.Sync == runtimesdk.RuntimeReadinessSyncUnbound &&
		h.Generation != nil && *h.Generation > 0 && h.InstanceId != "" && h.DataDir != nil &&
		validHash(h.AccountId.GetOrEmpty()) && h.AccountId.GetOrEmpty() != controlDigest([]byte(*h.DataDir)) &&
		slices.Contains(h.Capabilities, "readiness.v1") && slices.Contains(h.Capabilities, "openapi.v1") &&
		slices.Contains(h.Capabilities, "sync.bind.v1")
}

func (m *Manager) confirmSyncBinding(ctx context.Context, input json.RawMessage) (*runtimesdk.Client, runtimesdk.TriggerSyncRequest, error) {
	var target syncBindingTarget
	var request runtimesdk.TriggerSyncRequest
	changed := errors.New("sync target changed or unavailable; review the account and library again")
	if !localRuntimeEndpoint(m.Endpoint) || json.Unmarshal(input, &target) != nil || target.SpaceID == "" {
		return nil, request, changed
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil || !offersSyncBinding(health) {
		return nil, request, changed
	}
	raw, err := sdkJSON(client.GetHostAccount(ctx, m.authorizeRuntime))
	var account runtimesdk.HostAccountResponse
	if err != nil || json.Unmarshal(raw, &account) != nil || !account.SignedIn ||
		account.TransactionState != runtimesdk.HostAccountResponseTransactionStateNone || account.AccountId.GetOrEmpty() != target.User {
		return nil, request, changed
	}
	summary, err := m.statusSummary(ctx, client, health)
	if err != nil || summary["sync_binding"] != target {
		return nil, request, changed
	}
	owner, _, err := m.Health(ctx)
	if err != nil || owner.LanEnabled || !owner.StoreReady || !owner.StartupComplete || !matchesRuntime(*health, owner) ||
		owner.Generation != uint64(target.Generation) || owner.AccountID != target.AccountID ||
		!samePath(owner.DataDir, *health.DataDir) || !samePath(owner.InstallationRoot, m.DataRoot) {
		return nil, request, changed
	}
	request.BindAccountId = &target.SyncAccountID
	request.SpaceId = &target.SpaceID
	return client, request, nil
}
