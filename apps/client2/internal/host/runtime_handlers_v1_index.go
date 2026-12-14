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

func (m *Manager) executeV1IndexOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	if name != "index_rebuild" {
		return false, nil, nil
	}
	if len(input) > 0 {
		var rawObj map[string]json.RawMessage
		if err := json.Unmarshal(input, &rawObj); err != nil {
			return true, nil, err
		}
		if len(rawObj) > 0 {
			return true, nil, errors.New("index_rebuild takes no parameters")
		}
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return health != nil && slices.Contains(health.Capabilities, "openapi.v1"), nil, err
	}
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") || !slices.Contains(health.Capabilities, "index.v1.rebuild") {
		return false, nil, nil
	}
	if err := m.markV1Operation(id, ""); err != nil {
		return true, nil, err
	}
	raw, err := sdkJSON(client.RebuildIndex(ctx, runtimesdk.RebuildIndexJSONRequestBody{}, m.authorizeRuntime))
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
	var accepted runtimesdk.OperationAccepted
	if err := json.Unmarshal(raw, &accepted); err != nil {
		return true, nil, &unconfirmedError{id, err}
	}
	if accepted.OperationId == "" {
		return true, nil, &unconfirmedError{id, errors.New("Runtime operation receipt has no ID")}
	}
	if err := m.markV1Operation(id, accepted.OperationId); err != nil {
		return true, nil, &unconfirmedError{id, err}
	}
	out, err := m.finishIndexRebuild(ctx, accepted, slices.Contains(health.Capabilities, "sse.operations.v1"))
	if err != nil {
		var terminal *runtimeTerminalError
		if errors.As(err, &terminal) {
			return true, nil, err
		}
		return true, nil, &unconfirmedError{id, err}
	}
	return true, out, nil
}

func (m *Manager) finishIndexRebuild(ctx context.Context, accepted runtimesdk.OperationAccepted, stream bool) (json.RawMessage, error) {
	var terminalResult map[string]any
	err := m.waitRuntimeOperation(ctx, accepted, stream, func(event runtimesdk.OperationEvent) error {
		if event.Event == "completed" && event.Data.Result != nil {
			terminalResult = *event.Data.Result
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	summary := map[string]any{"operation_id": accepted.OperationId}
	if v, ok := terminalResult["reembedded"]; ok {
		summary["reembedded"] = v
	}
	if v, ok := terminalResult["dims"]; ok {
		summary["dims"] = v
	}
	return desktopEnvelope("reembed", summary)
}
