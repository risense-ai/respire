package host

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) RuntimeStatus(ctx context.Context) (json.RawMessage, error) {
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return nil, err
	}
	summary, err := m.statusSummary(ctx, client, health)
	if err != nil {
		return nil, err
	}
	status := "ok"
	if summary["store_ready"] != true || summary["credential_state"] == "pending" {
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
	}
	profile, err := m.coreConfigProfile()
	if err != nil {
		return nil, err
	}
	if !samePath(profile, *health.DataDir) {
		return nil, errors.New("Runtime status does not match the selected profile")
	}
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
		session["user"] = local.User
		session["addr"] = local.Addr
		session["has_token"] = local.Token != ""
		session["has_local_keys"] = local.Wrapped != "" || local.SecretKey != "" || local.Secret != ""
	} else if !errors.Is(err, os.ErrNotExist) {
		return nil, err
	}
	summary["data_dir"] = *health.DataDir
	if health.Status == runtimesdk.Starting {
		summary["credential_state"] = "pending"
		return summary, nil
	}
	if !*health.StoreReady {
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
		SpaceId       *string `json:"space_id"`
		MemoryCount   *int64  `json:"memory_count"`
		LocalTotal    *int64  `json:"local_total"`
		DiaryCount    *int64  `json:"diary_count"`
		IndexedCount  *int64  `json:"indexed_count"`
		LastUpdatedAt *string `json:"last_updated_at"`
	}
	if err := json.Unmarshal(raw, &light); err != nil ||
		light.SpaceId == nil || *light.SpaceId == "" ||
		light.MemoryCount == nil || *light.MemoryCount < 0 ||
		light.LocalTotal == nil || *light.LocalTotal < 0 ||
		light.DiaryCount == nil || *light.DiaryCount < 0 ||
		light.IndexedCount == nil || *light.IndexedCount < 0 {
		return nil, errors.New("Runtime light status is incomplete")
	}
	raw, err = sdkJSON(client.GetSyncStatus(ctx, m.authorizeRuntime))
	if err != nil {
		return nil, err
	}
	var syncStatus struct {
		SpaceId          *string                          `json:"space_id"`
		State            runtimesdk.SyncStatusResponseState `json:"state"`
		PendingOutbox    *int                             `json:"pending_outbox"`
		Conflicts        *int64                           `json:"conflicts"`
		RemoteAlive      *int64                           `json:"remote_alive"`
		RemoteConfigured *bool                            `json:"remote_configured"`
		Autosync         *bool                            `json:"autosync"`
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
	summary["local_total"] = *light.LocalTotal
	summary["local_alive"], summary["indexed_count"], summary["diary_count"] = *light.MemoryCount, *light.IndexedCount, *light.DiaryCount
	summary["max_updated_at"] = light.LastUpdatedAt
	summary["space_id"], summary["credential_state"] = *light.SpaceId, "available"
	session["has_token"] = *account.SignedIn || session["has_token"] == true
	if account.User != nil {
		session["user"] = *account.User
	}
	summary["remote_configured"] = *syncStatus.RemoteConfigured
	summary["autosync"] = *syncStatus.Autosync
	summary["sync_live"] = map[string]any{
		"phase":        syncStatus.State,
		"pending":      *syncStatus.PendingOutbox,
		"conflicts":    *syncStatus.Conflicts,
		"remote_alive": *syncStatus.RemoteAlive,
	}
	return summary, nil
}
