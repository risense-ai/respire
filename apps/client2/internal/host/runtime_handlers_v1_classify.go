package host

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) executeV1OrganizeClassify(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	if name != "organize_classify" {
		return false, nil, nil
	}
	var in struct {
		Limit   *int   `json:"limit"`
		Root    string `json:"root"`
		Backend string `json:"backend"`
		All     *bool  `json:"all"`
		Causal  *bool  `json:"causal"`
		Auto    *bool  `json:"auto"`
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
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") || !slices.Contains(health.Capabilities, "organize.v1.classify") {
		return false, nil, nil
	}
	isAuto := in.Auto != nil && *in.Auto
	body := runtimesdk.ApplyOrganizeClassifyJSONRequestBody{
		Limit:  in.Limit,
		All:    in.All,
		Causal: in.Causal,
		Auto:   in.Auto,
	}
	if v := strings.TrimSpace(in.Root); v != "" {
		body.Root = &v
	}
	if v := strings.TrimSpace(in.Backend); v != "" {
		b := runtimesdk.OrganizeClassifyRequestBackend(v)
		body.Backend = &b
	}
	raw, err := sdkJSON(client.ApplyOrganizeClassify(ctx, body, m.authorizeRuntime))
	if err != nil {
		if isAuto {
			return true, raw, classifyV1WriteError(id, err)
		}
		return true, raw, err
	}
	var resp struct {
		Mode     *string             `json:"mode"`
		Applied  *int                `json:"applied"`
		Summary  json.RawMessage     `json:"summary"`
		Items    []json.RawMessage   `json:"items"`
		Ops      []json.RawMessage   `json:"ops"`
		Warnings []string            `json:"warnings"`
		Backend  *string             `json:"backend"`
		APIBase  *string             `json:"api_base"`
		Model    *string             `json:"model"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil ||
		resp.Mode == nil || strings.TrimSpace(*resp.Mode) == "" ||
		resp.Applied == nil || *resp.Applied < 0 ||
		len(resp.Summary) == 0 || resp.Items == nil || resp.Ops == nil || resp.Warnings == nil {
		incErr := errors.New("Runtime organize_classify response is incomplete")
		if isAuto {
			return true, nil, &unconfirmedError{id, incErr}
		}
		return true, nil, incErr
	}
	status := "ok"
	if len(resp.Warnings) > 0 {
		status = "warn"
	}
	details := map[string]any{
		"mode":     *resp.Mode,
		"dry_run":  false,
		"items":    resp.Items,
		"ops":      resp.Ops,
		"warnings": resp.Warnings,
		"applied":  *resp.Applied,
	}
	if resp.Backend != nil {
		details["backend"] = *resp.Backend
	}
	if resp.APIBase != nil {
		details["api_base"] = *resp.APIBase
	}
	if resp.Model != nil {
		details["model"] = *resp.Model
	}
	out, err := json.Marshal(map[string]any{
		"command": "classify",
		"status":  status,
		"summary": resp.Summary,
		"details": details,
	})
	return true, out, err
}
