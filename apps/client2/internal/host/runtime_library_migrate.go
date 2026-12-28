//go:build linux || windows || (darwin && cgo)

package host

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"path/filepath"
	"time"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) MigrateLocalLibrary(ctx context.Context, confirmed LibraryDestination) error {
	return m.migrateLocalLibrary(ctx, confirmed, func(ctx context.Context, owner HealthInfo) error {
		return m.withVerifiedUnlockOwner(ctx, owner, func(held context.Context) error {
			return m.supplyMigrationSession(held, owner, nativeRuntimeCredentialStore(held))
		})
	})
}

func (m *Manager) migrationOwner(ctx context.Context, confirmed *LibraryDestination) (*runtimesdk.Client, HealthInfo, error) {
	client, health, err := m.confirmLibrary(ctx, *confirmed, runtimesdk.RuntimeReadinessLocalLocked)
	if err != nil {
		return nil, HealthInfo{}, err
	}
	owner, _, err := m.Health(ctx)
	if err != nil {
		return nil, HealthInfo{}, err
	}
	if owner.LanEnabled || owner.StoreReady || !owner.StartupComplete || !matchesRuntime(*health, owner) ||
		owner.Generation != uint64(confirmed.Generation) || !samePath(owner.DataDir, *health.DataDir) ||
		!samePath(owner.InstallationRoot, m.DataRoot) || !validHash(owner.AccountID) || health.AccountId.GetOrEmpty() != owner.AccountID {
		return nil, HealthInfo{}, errors.New("migration owner changed")
	}
	confirmed.DataDir = *health.DataDir
	return client, owner, nil
}

func (m *Manager) migrateLocalLibrary(ctx context.Context, confirmed LibraryDestination, supply func(context.Context, HealthInfo) error) error {
	if !m.migrationMu.TryLock() {
		return errors.New("library migration already pending")
	}
	defer m.migrationMu.Unlock()
	// Bound verification and factor intake separately. Conversion may outlive
	// the host helper lease and must run under Runtime's own library lock.
	prepare, cancel := context.WithTimeout(ctx, 75*time.Second)
	defer cancel()
	_, owner, err := m.migrationOwner(prepare, &confirmed)
	if err != nil {
		return err
	}
	if err := supply(prepare, owner); err != nil {
		return err
	}
	initial := confirmed
	client, current, err := m.migrationOwner(prepare, &confirmed)
	if err != nil {
		return err
	}
	current.CredentialState = owner.CredentialState
	if current != owner || confirmed != initial {
		return errors.New("Runtime changed after migration factor intake")
	}
	cancel()
	response, err := client.MigrateLocalLibrary(ctx, confirmed, m.authorizeRuntime)
	if err != nil {
		return err
	}
	if response.StatusCode != http.StatusOK {
		defer response.Body.Close()
		return &RuntimeHTTPError{Status: response.StatusCode, Detail: "library migration refused"}
	}
	parsed, err := runtimesdk.ParseMigrateLocalLibraryResponse(response)
	if err != nil || parsed.JSON200 == nil || !parsed.JSON200.Local.Valid() {
		return errors.New("unconfirmed library migration")
	}
	return nil
}

// Called only under the verified installation exclusion, after explicit consent.
func (m *Manager) supplyMigrationSession(ctx context.Context, owner HealthInfo, store hostCredentialStore) error {
	current, _, err := m.Health(ctx)
	if err != nil || current != owner {
		return errors.New("migration owner changed before factor intake")
	}
	profile, err := m.coreConfigProfile()
	if err != nil || !samePath(profile, owner.DataDir) {
		return errors.New("migration profile changed")
	}
	if off, err := m.runtimeServiceOff(profile); err != nil || off {
		return errors.New("migration unavailable")
	}
	path := filepath.Join(profile, "session.json")
	original, err := readCredentialConfig(path, controlFrameLimit)
	if err != nil {
		return errors.New("original session unavailable")
	}
	defer clear(original)
	var session runtimeSession
	if json.Unmarshal(original, &session) != nil {
		return errors.New("invalid original session")
	}
	account := session.User
	if account == "" {
		account = owner.DataDir
	}
	if controlDigest([]byte(account)) != owner.AccountID {
		return errors.New("original session belongs to another account")
	}
	if err := m.requireClearSessionRecovery(ctx, owner, path, original); err != nil {
		return err
	}
	version := uint64(1)
	if session.Version != nil {
		version = *session.Version
	}
	if version < 1 || version > 4 {
		return errors.New("unsupported original session")
	}
	super, pass, legacy, err := session.originalFactors(store, version)
	if err != nil || (version == 1 && pass == nil) || (version >= 2 && (super == nil || *super == "")) ||
		((version == 1 || version == 3) && (legacy == nil || *legacy == "")) {
		return errors.New("original factors unavailable")
	}
	frame := sessionUnlockFrame(owner, profile, original, super, pass, legacy)
	frame["schema_version"] = 1
	body, err := json.Marshal(frame)
	defer clear(body)
	if err != nil || len(body) > controlFrameLimit {
		return errors.New("invalid migration frame")
	}
	current, _, err = m.Health(ctx)
	if err != nil || current != owner {
		return errors.New("migration owner changed before delivery")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, m.Endpoint+"/api/runtime/unlock", bytes.NewReader(body))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	if err = m.authorizeRuntime(ctx, req); err != nil {
		return err
	}
	response, err := m.localClient.Do(req)
	if err != nil {
		return errors.New("migration factor intake unconfirmed")
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return &RuntimeHTTPError{Status: response.StatusCode, Detail: "factor intake refused"}
	}
	var receipt struct {
		Schema json.RawMessage `json:"schema_version"`
		Ready  *bool           `json:"store_ready"`
	}
	data, err := io.ReadAll(io.LimitReader(response.Body, controlFrameLimit+1))
	// The shipped V1 HTTP receipt contains only store_ready. An explicit
	// schema, when provided, must still identify the requested V1 protocol.
	if err != nil || len(data) > controlFrameLimit || json.Unmarshal(data, &receipt) != nil ||
		(len(receipt.Schema) != 0 && !bytes.Equal(bytes.TrimSpace(receipt.Schema), []byte("1"))) || receipt.Ready == nil || *receipt.Ready {
		return errors.New("invalid locked migration receipt")
	}
	return nil
}
