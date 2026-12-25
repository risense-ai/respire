package host

import (
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

const (
	ownerScopeBitGrantsRead    byte = 1 << 0
	ownerScopeBitGrantsRevoke  byte = 1 << 1
	ownerScopeBitQueryLogRead  byte = 1 << 3
	ownerScopeBitConflictsRead byte = 1 << 5
	ownerScopeBitGrantsCreate  byte = 1 << 6
)

var (
	validOwnerInstanceID    = regexp.MustCompile(`^[A-Za-z0-9_-]+$`)
	errOwnerHandshakeBypass = errors.New("owner handshake unavailable")
)

func (m *Manager) signOwnerProof(health *runtimesdk.HealthResponse, scopeBit byte) (string, error) {
	if health == nil || !slices.Contains(health.Capabilities, "auth.handshake.v1") {
		return "", errOwnerHandshakeBypass
	}
	if !validOwnerInstanceID.MatchString(health.InstanceId) {
		return "", errors.New("Runtime returned an unsafe instance identifier")
	}
	credDir := filepath.Join(m.DataRoot, "runtime", ".owner-credentials-"+health.InstanceId)
	credFile := filepath.Join(credDir, "secret")
	var fileInfo os.FileInfo
	for _, p := range []string{credDir, credFile} {
		info, err := os.Lstat(p)
		if err != nil {
			if errors.Is(err, os.ErrNotExist) {
				return "", errOwnerHandshakeBypass
			}
			return "", err
		}
		if info.Mode()&os.ModeSymlink != 0 || modelUninstallRedirect(info) {
			return "", errors.New("owner credential path must not be a symlink")
		}
		fileInfo = info
	}
	f, err := openLanCredential(credFile)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return "", errOwnerHandshakeBypass
		}
		return "", err
	}
	defer f.Close()
	current, err := f.Stat()
	if err != nil {
		return "", err
	}
	if !current.Mode().IsRegular() || !os.SameFile(fileInfo, current) || modelUninstallRedirect(current) {
		return "", errors.New("owner credential path must not be a symlink")
	}
	secret, err := io.ReadAll(io.LimitReader(f, 64))
	if err != nil {
		return "", err
	}
	if len(secret) != 48 {
		return "", errors.New("invalid owner credential record")
	}

	payload := make([]byte, 41)
	copy(payload[0:16], secret[32:48])
	binary.BigEndian.PutUint64(payload[16:24], uint64(time.Now().UnixMilli()))
	if _, err := rand.Read(payload[24:40]); err != nil {
		return "", err
	}
	payload[40] = scopeBit

	mac := hmac.New(sha256.New, secret[0:32])
	mac.Write([]byte("respire-local-owner-proof-v1\x00"))
	mac.Write(payload)
	return "rhp1_" + hex.EncodeToString(append(payload, mac.Sum(nil)...)), nil
}

func (m *Manager) ownerAuth(ctx context.Context, client *runtimesdk.Client, health *runtimesdk.HealthResponse, scope runtimesdk.OwnerAccessScope, scopeBit byte) (runtimesdk.RequestEditorFn, error) {
	proof, err := m.signOwnerProof(health, scopeBit)
	if err != nil {
		return nil, err
	}

	raw, err := sdkJSON(client.ExchangePrivateOwnerProof(ctx, runtimesdk.OwnerHandshakeRequest{
		Scopes: []runtimesdk.OwnerAccessScope{scope},
	}, func(_ context.Context, req *http.Request) error {
		req.Header.Set("X-Respire-Handshake-Proof", proof)
		return nil
	}))
	if err != nil {
		return nil, err
	}
	var lease runtimesdk.OwnerHandshakeResponse
	if err := json.Unmarshal(raw, &lease); err != nil {
		return nil, fmt.Errorf("invalid owner handshake response: %w", err)
	}
	if lease.AccessToken == "" || lease.TokenType != runtimesdk.Bearer || lease.ExpiresIn <= 0 || lease.ExpiresIn > 300 ||
		len(lease.Scopes) != 1 || lease.Scopes[0] != scope {
		return nil, errors.New("Runtime returned an invalid owner lease")
	}
	return func(_ context.Context, req *http.Request) error {
		req.Header.Set("Authorization", "Bearer "+lease.AccessToken)
		return nil
	}, nil
}

func (m *Manager) executeV1OwnerOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	var scope runtimesdk.OwnerAccessScope
	var scopeBit byte
	switch name {
	case "grant_create":
		scopeBit = ownerScopeBitGrantsCreate
	case "grant_list":
		scope, scopeBit = runtimesdk.GrantsRead, ownerScopeBitGrantsRead
	case "grant_revoke":
		scope, scopeBit = runtimesdk.GrantsRevoke, ownerScopeBitGrantsRevoke
	case "sync_conflicts":
		scope, scopeBit = runtimesdk.SyncConflictsRead, ownerScopeBitConflictsRead
	case "query_log":
		scope, scopeBit = runtimesdk.QueryLogRead, ownerScopeBitQueryLogRead
	default:
		return false, nil, nil
	}

	var in struct {
		ID    string `json:"id"`
		Root  string `json:"root"`
		Label string `json:"label"`
		All   bool   `json:"all"`
		Limit *int   `json:"limit"`
		Stats bool   `json:"stats"`
	}
	if len(input) > 0 {
		if err := json.Unmarshal(input, &in); err != nil {
			return true, nil, err
		}
	}
	if name == "query_log" {
		if in.Stats || (in.Limit != nil && (*in.Limit < 1 || *in.Limit > 200)) {
			return false, nil, nil
		}
	}
	var rootID uuid.UUID
	if name == "grant_create" {
		trimmedRoot := strings.TrimSpace(in.Root)
		if trimmedRoot == "" {
			return true, nil, errors.New("grant_create requires root")
		}
		parsed, err := uuid.Parse(trimmedRoot)
		if err != nil {
			return true, nil, fmt.Errorf("grant_create requires a valid root UUID: %w", err)
		}
		if strings.TrimSpace(in.Label) == "" || len(in.Label) > 128 {
			return true, nil, errors.New("grant_create requires a label of 1-128 bytes")
		}
		rootID = parsed
	}
	var grantID uuid.UUID
	if name == "grant_revoke" {
		trimmed := strings.TrimSpace(in.ID)
		if trimmed == "" {
			return true, nil, errors.New("grant_revoke requires id")
		}
		parsed, err := uuid.Parse(trimmed)
		if err != nil {
			return true, nil, fmt.Errorf("grant_revoke requires a valid grant UUID: %w", err)
		}
		grantID = parsed
	}

	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return health != nil && slices.Contains(health.Capabilities, "openapi.v1"), nil, err
	}
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") {
		return false, nil, nil
	}
	if name == "grant_create" {
		if !slices.Contains(health.Capabilities, "grants.v1.create") {
			return false, nil, nil
		}
		proof, err := m.signOwnerProof(health, scopeBit)
		if err != nil {
			return true, nil, err
		}
		if err := m.markV1Operation(id, ""); err != nil {
			return true, nil, err
		}
		raw, err := sdkJSON(client.CreateAccessGrant(ctx, runtimesdk.CreateAccessGrantJSONRequestBody{
			RootId: rootID,
			Label:  in.Label,
		}, func(_ context.Context, req *http.Request) error {
			req.Header.Set("X-Respire-Handshake-Proof", proof)
			return nil
		}))
		if err != nil {
			return true, raw, classifyV1WriteError(id, err)
		}
		out, err := desktopEnvelopeWithDetails(name, map[string]any{"action": "create"}, json.RawMessage(raw))
		return true, out, err
	}
	authFn, err := m.ownerAuth(ctx, client, health, scope, scopeBit)
	if err != nil {
		if errors.Is(err, errOwnerHandshakeBypass) {
			return false, nil, nil
		}
		return true, nil, err
	}

	if name == "grant_revoke" {
		if err := m.markV1Operation(id, ""); err != nil {
			return true, nil, err
		}
		raw, err := sdkJSON(client.RevokeAccessGrant(ctx, grantID, authFn))
		if err != nil {
			return true, raw, classifyV1WriteError(id, err)
		}
		out, err := desktopEnvelopeWithDetails(name, map[string]any{"id": grantID.String(), "revoked": true}, json.RawMessage(raw))
		return true, out, err
	}

	switch name {
	case "grant_list":
		raw, err := sdkJSON(client.ListAccessGrants(ctx, authFn))
		if err != nil {
			return true, nil, err
		}
		var resp runtimesdk.AccessGrantListResponse
		if err := json.Unmarshal(raw, &resp); err != nil || resp.Items == nil {
			return true, nil, errors.New("Runtime returned incomplete grant list")
		}
		out, err := desktopEnvelopeWithDetails(name, map[string]any{"count": len(resp.Items)}, resp.Items)
		return true, out, err
	case "sync_conflicts":
		var params *runtimesdk.ListSyncConflictsParams
		if in.All {
			all := true
			params = &runtimesdk.ListSyncConflictsParams{IncludeProcessed: &all}
		}
		raw, err := sdkJSON(client.ListSyncConflicts(ctx, params, authFn))
		if err != nil {
			return true, nil, err
		}
		var resp runtimesdk.SyncConflictListResponse
		if err := json.Unmarshal(raw, &resp); err != nil || resp.Items == nil {
			return true, nil, errors.New("Runtime returned incomplete sync conflicts")
		}
		out, err := desktopEnvelopeWithDetails(name, map[string]any{"count": len(resp.Items)}, resp.Items)
		return true, out, err
	case "query_log":
		var params *runtimesdk.GetQueryLogParams
		if in.Limit != nil {
			params = &runtimesdk.GetQueryLogParams{Limit: in.Limit}
		}
		raw, err := sdkJSON(client.GetQueryLog(ctx, params, authFn))
		if err != nil {
			return true, nil, err
		}
		var resp runtimesdk.QueryLogResponse
		if err := json.Unmarshal(raw, &resp); err != nil || resp.Items == nil {
			return true, nil, errors.New("Runtime returned incomplete query log")
		}
		out, err := desktopEnvelopeWithDetails(name, resp.Stats, resp.Items)
		return true, out, err
	}
	return false, nil, nil
}
