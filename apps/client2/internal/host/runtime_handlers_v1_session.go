package host

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) executeV1SessionImportApply(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	if name != "session_import_apply" {
		return false, nil, nil
	}
	var in struct {
		ID    string `json:"id"`
		Since string `json:"since"`
		Cwd   string `json:"cwd"`
		Model string `json:"model"`
		Limit *int   `json:"limit"`
	}
	if len(input) > 0 {
		dec := json.NewDecoder(strings.NewReader(string(input)))
		dec.DisallowUnknownFields()
		if err := dec.Decode(&in); err != nil {
			return true, nil, err
		}
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return health != nil && slices.Contains(health.Capabilities, "openapi.v1"), nil, err
	}
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") || !slices.Contains(health.Capabilities, "sessions.v1.import_apply") {
		return false, nil, nil
	}
	body := runtimesdk.ApplySessionImportJSONRequestBody{Limit: in.Limit}
	if v := strings.TrimSpace(in.ID); v != "" {
		body.Id = &v
	}
	if v := strings.TrimSpace(in.Since); v != "" {
		body.Since = &v
	}
	if v := strings.TrimSpace(in.Cwd); v != "" {
		body.Cwd = &v
	}
	if v := strings.TrimSpace(in.Model); v != "" {
		body.Model = &v
	}
	if err := m.markV1Operation(id, ""); err != nil {
		return true, nil, err
	}
	raw, err := sdkJSON(client.ApplySessionImport(ctx, body, m.authorizeRuntime))
	if err != nil {
		return true, raw, classifyV1WriteError(id, err)
	}
	type platformEntry struct {
		ID    *string `json:"id"`
		Count *int    `json:"count"`
	}
	var resp struct {
		Imported          *int            `json:"imported"`
		Scanned           *int            `json:"scanned"`
		SkippedImported   *int            `json:"skipped_imported"`
		DeferredByLimit   *int            `json:"deferred_by_limit"`
		NoInstalledStores *bool           `json:"no_installed_stores"`
		ByPlatform        []platformEntry `json:"by_platform"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil ||
		resp.Imported == nil || *resp.Imported < 0 ||
		resp.Scanned == nil || *resp.Scanned < 0 ||
		resp.SkippedImported == nil || *resp.SkippedImported < 0 ||
		resp.DeferredByLimit == nil || *resp.DeferredByLimit < 0 ||
		resp.NoInstalledStores == nil || resp.ByPlatform == nil {
		return true, nil, &unconfirmedError{id, errors.New("Runtime session_import_apply response is incomplete")}
	}
	for _, entry := range resp.ByPlatform {
		if entry.ID == nil || strings.TrimSpace(*entry.ID) == "" || entry.Count == nil || *entry.Count < 0 {
			return true, nil, &unconfirmedError{id, errors.New("Runtime session_import_apply response is incomplete")}
		}
	}
	status := "ok"
	summary := map[string]any{
		"imported":          *resp.Imported,
		"scanned":           *resp.Scanned,
		"deferred_by_limit": *resp.DeferredByLimit,
		"by_platform":       resp.ByPlatform,
	}
	if *resp.NoInstalledStores {
		status = "skip"
		summary = map[string]any{"reason": "no installed session stores detected"}
	} else if *resp.Imported == 0 {
		status = "skip"
		summary = map[string]any{
			"imported":          0,
			"scanned":           *resp.Scanned,
			"skipped_imported":  *resp.SkippedImported,
			"deferred_by_limit": *resp.DeferredByLimit,
		}
	}
	out, err := json.Marshal(map[string]any{
		"command": "extract",
		"status":  status,
		"summary": summary,
		"details": map[string]any{},
	})
	return true, out, err
}
