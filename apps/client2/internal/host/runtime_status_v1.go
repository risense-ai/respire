package host

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) RuntimeStatus(ctx context.Context) (json.RawMessage, error) {
	if !localRuntimeEndpoint(m.Endpoint) {
		return nil, errors.New("local Runtime required")
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return nil, err
	}
	summary, err := m.statusSummary(ctx, client, health)
	if err != nil {
		return nil, err
	}
	status := "ok"
	if summary["unlocked"] != true || summary["credential_state"] == "pending" || summary["sync_binding_error"] == true {
		status = "warn"
	}
	return json.Marshal(map[string]any{"command": "status", "status": status, "summary": summary, "errors": []string{}})
}

func (m *Manager) statusSummary(ctx context.Context, client *runtimesdk.Client, health *runtimesdk.HealthResponse) (map[string]any, error) {
	if health == nil || health.StoreReady == nil || health.DataDir == nil || *health.DataDir == "" {
		return nil, errors.New("Runtime v1 health response is incomplete")
	}
	session := map[string]any{"user": "", "addr": "", "has_local_keys": false, "has_token": false}
	summary := map[string]any{
		"store_ready":    *health.StoreReady,
		"unlocked":       *health.StoreReady,
		"local_total":    health.LocalTotal,
		"workspace_mode": health.WorkspaceMode,
		"workspace":      health.WorkspaceMode,
		"account_id":     health.AccountId,
		"session":        session,
		"inference":      health.Inference,
	}
	profile, err := m.coreConfigProfile()
	if err != nil {
		return nil, err
	}
	if !samePath(profile, *health.DataDir) {
		return nil, errors.New("Runtime status does not match the selected profile")
	}
	advertised := slices.Contains(health.Capabilities, "readiness.v1")
	if target := libraryDestination(health); target != nil {
		summary["library_destination"] = target
	}
	// Preserve account custody checks for linked spaces without consulting a session on first use.
	linked := health.Readiness != nil && health.Readiness.Local == runtimesdk.RuntimeReadinessLocalReady &&
		health.Readiness.Sync == runtimesdk.RuntimeReadinessSyncReady && *health.StoreReady
	// A saved session can still be signed out when Runtime cannot sync.
	blockedSync := advertised && *health.StoreReady && health.Readiness != nil &&
		health.Readiness.Local == runtimesdk.RuntimeReadinessLocalReady &&
		health.Readiness.Migration == runtimesdk.RuntimeReadinessMigrationNone &&
		(health.Readiness.Sync == runtimesdk.RuntimeReadinessSyncLocked || health.Readiness.Sync == runtimesdk.RuntimeReadinessSyncUnavailable)
	var binding *syncBindingTarget
	canBind := offersSyncBinding(health)
	if canBind {
		raw, err := sdkJSON(client.GetHostAccount(ctx, m.authorizeRuntime))
		var account runtimesdk.HostAccountResponse
		if err != nil || json.Unmarshal(raw, &account) != nil || !account.TransactionState.Valid() {
			// Unknown sync authorization must not suppress available local reads.
			canBind = false
			summary["sync_binding_error"] = true
		} else {
			user := account.AccountId.GetOrEmpty()
			canBind = account.SignedIn && account.TransactionState == runtimesdk.HostAccountResponseTransactionStateNone &&
				strings.TrimSpace(user) != "" && (health.AccountId.GetOrEmpty() == controlDigest([]byte(user)) ||
				health.AccountId.GetOrEmpty() == controlDigest([]byte("local")))
		}
		if canBind {
			session["user"] = account.AccountId.GetOrEmpty()
		}
	}
	if !advertised || linked || blockedSync || canBind {
		data, err := readCredentialConfig(filepath.Join(profile, "session.json"), 1<<20)
		if err == nil {
			defer clear(data)
			var local *struct {
				User, Addr, Token, Secret string
				SecretKey                 string `json:"secret_key"`
				Wrapped                   string `json:"wrapped_urk"`
			}
			if json.Unmarshal(data, &local) != nil || local == nil {
				return nil, errors.New("invalid local Runtime session")
			}
			if blockedSync || canBind {
				saved := strings.TrimSpace(local.Token) != "" && strings.TrimSpace(local.User) != "" &&
					(canBind && session["user"] == local.User || !canBind && controlDigest([]byte(local.User)) == health.AccountId.GetOrEmpty())
				session["has_token"] = saved
				if canBind && saved && bindingServerAddress(local.Addr) {
					session["user"] = local.User
					binding = &syncBindingTarget{
						LibraryDestination: LibraryDestination{DataDir: WindowsDOSPath(*health.DataDir), InstanceId: health.InstanceId, Generation: *health.Generation},
						AccountID:          health.AccountId.GetOrEmpty(), SyncAccountID: controlDigest([]byte(local.User)), User: local.User, Server: local.Addr,
					}
				}
			} else {
				session["user"] = local.User
				session["addr"] = local.Addr
				session["has_token"] = local.Token != ""
				session["has_local_keys"] = local.Wrapped != "" || local.SecretKey != "" || local.Secret != ""
			}
		} else if !errors.Is(err, os.ErrNotExist) {
			return nil, err
		}
	}
	summary["data_dir"] = *health.DataDir
	if health.Status == runtimesdk.HealthResponseStatusStarting {
		summary["credential_state"] = "pending"
		return summary, nil
	}
	var readiness *runtimesdk.RuntimeReadiness
	if advertised {
		readiness = health.Readiness
		if readiness == nil || !readiness.Local.Valid() || !readiness.Migration.Valid() || !readiness.Sync.Valid() ||
			*health.StoreReady != (readiness.Local == runtimesdk.RuntimeReadinessLocalReady) {
			summary["readiness"] = nil
			summary["unlocked"] = false
			summary["credential_state"] = "pending"
			return summary, nil
		}
		summary["readiness"] = readiness
		summary["unlocked"] = readiness.Local == runtimesdk.RuntimeReadinessLocalReady
		if summary["unlocked"] != true || !slices.Contains(health.Capabilities, "openapi.v1") {
			return summary, nil
		}
	} else if !*health.StoreReady {
		summary["credential_state"] = "required"
		return summary, nil
	}
	if !slices.Contains(health.Capabilities, "openapi.v1") {
		return nil, errors.New("Runtime does not advertise openapi.v1")
	}
	raw, err := sdkJSON(client.GetLightStatus(ctx, nil, m.authorizeRuntime))
	if err != nil {
		return nil, err
	}
	var light struct {
		SpaceId        *string        `json:"space_id"`
		MemoryCount    *int64         `json:"memory_count"`
		LocalTotal     *int64         `json:"local_total"`
		DiaryCount     *int64         `json:"diary_count"`
		IndexedCount   *int64         `json:"indexed_count"`
		LastUpdatedAt  *string        `json:"last_updated_at"`
		RetrievalIndex map[string]any `json:"retrieval_index"`
		ModelOperation map[string]any `json:"model_operation"`
		Inference      map[string]any `json:"inference"`
	}
	if err := json.Unmarshal(raw, &light); err != nil ||
		light.SpaceId == nil || *light.SpaceId == "" ||
		light.MemoryCount == nil || *light.MemoryCount < 0 ||
		light.LocalTotal == nil || *light.LocalTotal < 0 ||
		light.DiaryCount == nil || *light.DiaryCount < 0 ||
		light.IndexedCount == nil || *light.IndexedCount < 0 {
		return nil, errors.New("Runtime light status is incomplete")
	}
	summary["local_total"] = *light.LocalTotal
	summary["local_alive"], summary["indexed_count"], summary["diary_count"] = *light.MemoryCount, *light.IndexedCount, *light.DiaryCount
	summary["max_updated_at"] = light.LastUpdatedAt
	summary["space_id"], summary["credential_state"] = *light.SpaceId, "available"
	if binding != nil {
		binding.SpaceID = *light.SpaceId
		summary["sync_binding"] = *binding
	}
	if light.RetrievalIndex != nil {
		summary["retrieval_index"] = light.RetrievalIndex
	}
	if light.ModelOperation != nil {
		summary["model_operation"] = light.ModelOperation
	}
	if light.Inference != nil {
		summary["inference"] = light.Inference
	}
	// Local reads do not depend on sync credentials or a cloud account.
	if readiness != nil && readiness.Sync != runtimesdk.RuntimeReadinessSyncReady {
		return summary, nil
	}
	raw, err = sdkJSON(client.GetSyncStatus(ctx, m.authorizeRuntime))
	if err != nil {
		return nil, err
	}
	var syncStatus struct {
		SpaceId          *string                            `json:"space_id"`
		State            runtimesdk.SyncStatusResponseState `json:"state"`
		PendingOutbox    *int                               `json:"pending_outbox"`
		Conflicts        *int64                             `json:"conflicts"`
		RemoteAlive      *int64                             `json:"remote_alive"`
		Pulled           *int64                             `json:"pulled"`
		Pushed           *int64                             `json:"pushed"`
		Error            *string                            `json:"error"`
		RemoteConfigured *bool                              `json:"remote_configured"`
		Autosync         *bool                              `json:"autosync"`
		ServerAddr       *string                            `json:"server_addr"`
		SyncScheduler    map[string]any                     `json:"sync_scheduler"`
		LastSuccessAt    *string                            `json:"last_success_at"`
		LastSyncAt       *string                            `json:"last_sync_at"`
		LastSyncedAt     *string                            `json:"last_synced_at"`
	}
	if err := json.Unmarshal(raw, &syncStatus); err != nil ||
		syncStatus.SpaceId == nil || *syncStatus.SpaceId == "" ||
		!syncStatus.State.Valid() || syncStatus.PendingOutbox == nil ||
		syncStatus.Conflicts == nil || syncStatus.RemoteAlive == nil ||
		syncStatus.RemoteConfigured == nil || syncStatus.Autosync == nil {
		return nil, errors.New("Runtime sync status is incomplete")
	}
	if *syncStatus.SpaceId != *light.SpaceId {
		return nil, errors.New("Runtime active space changed during status check")
	}
	raw, err = sdkJSON(client.GetHostAccount(ctx, m.authorizeRuntime))
	if err != nil {
		return nil, err
	}
	var account struct {
		SignedIn         *bool                                           `json:"signed_in"`
		User             *string                                         `json:"account_id"`
		TransactionState *runtimesdk.HostAccountResponseTransactionState `json:"transaction_state"`
	}
	if err := json.Unmarshal(raw, &account); err != nil ||
		account.SignedIn == nil || account.TransactionState == nil || !account.TransactionState.Valid() {
		return nil, errors.New("Runtime account status is incomplete")
	}
	session["has_token"] = *account.SignedIn || session["has_token"] == true
	if account.User != nil {
		session["user"] = *account.User
	}
	summary["remote_configured"] = *syncStatus.RemoteConfigured
	summary["autosync"] = *syncStatus.Autosync
	if syncStatus.ServerAddr != nil {
		summary["server_addr"] = *syncStatus.ServerAddr
	}
	if syncStatus.SyncScheduler != nil {
		summary["sync_scheduler"] = syncStatus.SyncScheduler
	}
	syncLive := map[string]any{
		"phase":        syncStatus.State,
		"pending":      *syncStatus.PendingOutbox,
		"conflicts":    *syncStatus.Conflicts,
		"remote_alive": *syncStatus.RemoteAlive,
	}
	if syncStatus.Pulled != nil {
		syncLive["pulled"] = *syncStatus.Pulled
	}
	if syncStatus.Pushed != nil {
		syncLive["pushed"] = *syncStatus.Pushed
	}
	if syncStatus.Error != nil {
		syncLive["error"] = *syncStatus.Error
	}
	for key, value := range map[string]*string{
		"last_success_at": syncStatus.LastSuccessAt,
		"last_sync_at":    syncStatus.LastSyncAt,
		"last_synced_at":  syncStatus.LastSyncedAt,
	} {
		if value != nil {
			syncLive[key] = *value
		}
	}
	summary["sync_live"] = syncLive
	return summary, nil
}
