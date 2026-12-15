package host

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"slices"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) executeV1MiscOperation(ctx context.Context, name, _ string, input json.RawMessage) (bool, json.RawMessage, error) {
	if name != "model_probe" {
		return false, nil, nil
	}
	var textPtr *string
	if len(input) > 0 {
		var rawObj map[string]json.RawMessage
		if err := json.Unmarshal(input, &rawObj); err != nil {
			return true, nil, err
		}
		if rawText, ok := rawObj["text"]; ok {
			if bytes.Equal(bytes.TrimSpace(rawText), []byte("null")) {
				return true, nil, errors.New("probe text must be a string")
			}
			var s string
			if err := json.Unmarshal(rawText, &s); err != nil {
				return true, nil, err
			}
			textPtr = &s
		}
	}
	client, health, err := m.runtimeDiscoveryAuth(ctx)
	if err != nil {
		return health != nil && slices.Contains(health.Capabilities, "openapi.v1"), nil, err
	}
	if health == nil || !slices.Contains(health.Capabilities, "openapi.v1") || !slices.Contains(health.Capabilities, "models.v1.active_probe") {
		return false, nil, nil
	}
	raw, err := sdkJSON(client.ProbeActiveModel(ctx, runtimesdk.ProbeActiveModelJSONRequestBody{
		Text: textPtr,
	}, m.authorizeRuntime))
	if err != nil {
		return true, raw, err
	}
	out, err := desktopEnvelopeWithDetails("model", json.RawMessage(raw), nil)
	return true, out, err
}
