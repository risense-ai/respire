package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func classifyAutoWriteError(id string, err error) error {
	var rejected *RuntimeHTTPError
	if !errors.As(err, &rejected) || rejected == nil ||
		!rejected.ValidProblem ||
		strings.HasSuffix(rejected.Code, "_outcome_unknown") ||
		rejected.Status == http.StatusBadGateway ||
		rejected.Status == http.StatusGatewayTimeout {
		return &unconfirmedError{id, err}
	}
	return err
}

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
		SpaceID string `json:"space_id"`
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
	if v := strings.TrimSpace(in.SpaceID); v != "" {
		body.SpaceId = &v
	}
	if isAuto {
		if err := m.markV1Operation(id, ""); err != nil {
			return true, nil, err
		}
	}
	raw, err := sdkJSON(client.ApplyOrganizeClassify(ctx, body, m.authorizeRuntime))
	if err != nil {
		if isAuto {
			return true, raw, classifyAutoWriteError(id, err)
		}
		return true, raw, err
	}
	expectedMode := "standard"
	if isAuto {
		expectedMode = "auto"
	} else if in.Causal != nil && *in.Causal {
		expectedMode = "causal"
	}
	var resp struct {
		Mode     *string           `json:"mode"`
		Applied  *int              `json:"applied"`
		Summary  json.RawMessage   `json:"summary"`
		Items    []json.RawMessage `json:"items"`
		Ops      []json.RawMessage `json:"ops"`
		Warnings []string          `json:"warnings"`
		Backend  *string           `json:"backend"`
		APIBase  *string           `json:"api_base"`
		Model    *string           `json:"model"`
		Report   json.RawMessage   `json:"report"`
	}
	var summaryObj map[string]any
	if err := json.Unmarshal(raw, &resp); err != nil ||
		resp.Mode == nil || *resp.Mode != expectedMode ||
		resp.Applied == nil || *resp.Applied < 0 ||
		(isAuto && *resp.Applied != len(resp.Ops)) ||
		json.Unmarshal(resp.Summary, &summaryObj) != nil || summaryObj == nil ||
		resp.Items == nil || resp.Ops == nil || resp.Warnings == nil ||
		!validClassifyOps(resp.Ops) {
		incErr := errors.New("Runtime organize_classify response is incomplete")
		if isAuto {
			return true, nil, &unconfirmedError{id, incErr}
		}
		return true, nil, incErr
	}
	status := "ok"
	var reportErrors []string
	if len(resp.Report) > 0 && string(resp.Report) != "null" {
		var rep struct {
			Status string   `json:"status"`
			Errors []string `json:"errors"`
		}
		if err := json.Unmarshal(resp.Report, &rep); err == nil {
			switch rep.Status {
			case "fail", "warn", "skip", "pending":
				status = rep.Status
			}
			reportErrors = rep.Errors
		}
	}
	if status == "ok" && len(resp.Warnings) > 0 {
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
	if len(resp.Report) > 0 && string(resp.Report) != "null" {
		details["report"] = resp.Report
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
	envelope := map[string]any{
		"command": "classify",
		"status":  status,
		"summary": resp.Summary,
		"details": details,
	}
	if len(reportErrors) > 0 {
		envelope["errors"] = reportErrors
	}
	out, err := json.Marshal(envelope)
	return true, out, err
}

func validClassifyOps(ops []json.RawMessage) bool {
	seen := make(map[string]struct{}, len(ops))
	for _, rawOp := range ops {
		var op struct {
			ID     *string `json:"id"`
			Parent *string `json:"parent"`
		}
		if err := json.Unmarshal(rawOp, &op); err != nil ||
			op.ID == nil || strings.TrimSpace(*op.ID) == "" ||
			op.Parent == nil {
			return false
		}
		if _, dup := seen[*op.ID]; dup {
			return false
		}
		seen[*op.ID] = struct{}{}
	}
	return true
}
