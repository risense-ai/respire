package host

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) executeV1ShareOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	if name != "memory_share_preview" && name != "memory_share_import" {
		return false, nil, nil
	}
	var args struct {
		Path   string `json:"path"`
		Parent string `json:"parent"`
		Title  string `json:"title"`
		Force  bool   `json:"force"`
	}
	if len(input) > 0 {
		dec := json.NewDecoder(strings.NewReader(string(input)))
		dec.DisallowUnknownFields()
		if err := dec.Decode(&args); err != nil {
			return true, nil, err
		}
	}
	if strings.TrimSpace(args.Path) == "" {
		return true, nil, errors.New("path is required")
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return health != nil && slices.Contains(health.Capabilities, "openapi.v1"), nil, err
	}
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") || !slices.Contains(health.Capabilities, "memories.v1.share.import") {
		return false, nil, nil
	}
	payloadBytes, err := os.ReadFile(args.Path)
	if err != nil {
		return true, nil, err
	}
	payload := string(payloadBytes)
	var titlePtr, parentPtr *string
	if t := strings.TrimSpace(args.Title); t != "" {
		titlePtr = &t
	}
	if p := strings.TrimSpace(args.Parent); p != "" {
		parentPtr = &p
	}

	if name == "memory_share_preview" {
		raw, err := sdkJSON(client.PreviewMemoryShareImport(ctx, runtimesdk.PreviewMemoryShareImportJSONRequestBody{
			Payload: payload,
			Title:   titlePtr,
		}, m.authorizeRuntime))
		if err != nil {
			return true, raw, err
		}
		var preview runtimesdk.ShareImportPreviewResponse
		if err := json.Unmarshal(raw, &preview); err != nil {
			return true, nil, err
		}
		summary := map[string]any{
			"need_go":    true,
			"root":       preview.RootTitle,
			"entries":    preview.Count,
			"chars":      preview.Chars,
			"candidates": len(preview.Candidates),
		}
		out, err := desktopEnvelopeWithDetails("share-import", summary, json.RawMessage(raw))
		return true, out, err
	}

	var forcePtr *bool
	if args.Force {
		f := true
		forcePtr = &f
	}
	if err := m.markV1Operation(id, ""); err != nil {
		return true, nil, err
	}
	raw, err := sdkJSON(client.ImportMemoryShare(ctx, runtimesdk.ImportMemoryShareJSONRequestBody{
		Payload: payload,
		Parent:  parentPtr,
		Title:   titlePtr,
		Force:   forcePtr,
	}, m.authorizeRuntime))
	if err != nil {
		var rejected *RuntimeHTTPError
		uncertain := !errors.As(err, &rejected) ||
			strings.HasSuffix(rejected.Code, "_outcome_unknown") ||
			(rejected.Code == "" && (rejected.Status == http.StatusConflict || rejected.Status >= 500))
		if uncertain {
			return true, raw, &unconfirmedError{id, err}
		}
		return true, raw, err
	}
	var result runtimesdk.ShareImportResponse
	if err := json.Unmarshal(raw, &result); err != nil {
		return true, nil, err
	}
	status := "ok"
	if result.Orphaned > 0 || result.Skipped > 0 {
		status = "warn"
	}
	out, err := json.Marshal(map[string]any{
		"command": "share-import",
		"status":  status,
		"summary": json.RawMessage(raw),
		"details": map[string]any{},
	})
	return true, out, err
}
