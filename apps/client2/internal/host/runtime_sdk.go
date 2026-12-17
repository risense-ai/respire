package host

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

type RuntimeHTTPError struct {
	Status       int
	Code         string
	Detail       string
	ValidProblem bool
}

func (e *RuntimeHTTPError) Error() string {
	return fmt.Sprintf("Runtime HTTP %d [%s]: %s", e.Status, e.Code, e.Detail)
}

func (m *Manager) RuntimeSupports(ctx context.Context, capability string) (bool, error) {
	_, supported, err := m.runtimeSDK(ctx, capability)
	return supported, err
}

func (m *Manager) operationHTTPClient() *http.Client {
	if m.localClient == nil {
		return &http.Client{
			Transport:     &http.Transport{Proxy: nil},
			CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
		}
	}
	clone := *m.localClient
	clone.Timeout = 0
	return &clone
}

func (m *Manager) runtimeSDK(ctx context.Context, capability string) (*runtimesdk.Client, bool, error) {
	client, err := runtimesdk.NewClient(m.Endpoint, runtimesdk.WithHTTPClient(m.operationHTTPClient()))
	if err != nil {
		return nil, false, err
	}
	health, err := discoverRuntime(ctx, client)
	return client, health != nil && slices.Contains(health.Capabilities, capability), err
}

func (m *Manager) runtimeDiscoveryAuth(ctx context.Context) (*runtimesdk.Client, *runtimesdk.HealthResponse, error) {
	client, err := runtimesdk.NewClient(m.Endpoint, runtimesdk.WithHTTPClient(m.operationHTTPClient()))
	if err != nil {
		return nil, nil, err
	}
	health, err := discoverRuntime(ctx, client, m.authorizeRuntime)
	return client, health, err
}

// Read existing installation credentials; discovery must never create credentials.
func (m *Manager) authorizeRuntime(ctx context.Context, req *http.Request) error {
	token := strings.TrimSpace(os.Getenv("RSRS_RPC_TOKEN"))
	if token == "" {
		raw, err := readCredentialConfig(filepath.Join(m.DataRoot, "runtime", "token"), 65536)
		if err != nil {
			return err
		}
		token = strings.TrimSpace(string(raw))
	}
	if token == "" || strings.ContainsAny(token, "\x00\r\n") {
		return errors.New("Runtime authentication token is invalid")
	}
	req.Header.Set("Authorization", "Bearer "+token)
	return nil
}

func sdkJSON(response *http.Response, err error) (json.RawMessage, error) {
	if err != nil {
		return nil, err
	}
	defer response.Body.Close()
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		var problem runtimesdk.ProblemDetails
		dec := json.NewDecoder(response.Body)
		if decodeErr := dec.Decode(&problem); decodeErr != nil {
			return nil, &RuntimeHTTPError{Status: response.StatusCode, Detail: decodeErr.Error()}
		}
		var trailing any
		trailingEOF := errors.Is(dec.Decode(&trailing), io.EOF)
		validProblem := trailingEOF &&
			strings.TrimSpace(problem.Type) != "" &&
			strings.TrimSpace(problem.Title) != "" &&
			strings.TrimSpace(problem.Detail) != "" &&
			strings.TrimSpace(problem.Code) != "" &&
			problem.Status == response.StatusCode
		return nil, &RuntimeHTTPError{
			Status:       response.StatusCode,
			Code:         problem.Code,
			Detail:       problem.Title + ": " + problem.Detail,
			ValidProblem: validProblem,
		}
	}
	if response.StatusCode == http.StatusNoContent {
		return json.RawMessage("{}"), nil
	}
	var raw json.RawMessage
	dec := json.NewDecoder(response.Body)
	if err := dec.Decode(&raw); err != nil {
		return nil, err
	}
	var trailing any
	if err := dec.Decode(&trailing); !errors.Is(err, io.EOF) {
		return nil, errors.New("trailing data after JSON response")
	}
	return raw, nil
}

func desktopEnvelope(command string, summary any) (json.RawMessage, error) {
	return json.Marshal(map[string]any{"command": command, "status": "ok", "summary": summary})
}

type ModelSwitchReceipt struct {
	*runtimesdk.OperationAccepted
	Stream bool `json:"stream"`
	Legacy bool `json:"legacy,omitempty"`
}

func (m *Manager) StartModelSwitch(ctx context.Context, model, engine, variant string) (ModelSwitchReceipt, error) {
	if model == "" {
		model = DefaultModelID
	}
	definition, variant, _, err := selectedModelVariant(model, variant)
	if err != nil {
		return ModelSwitchReceipt{}, err
	}
	if err := validateModelEngine(engine); err != nil {
		return ModelSwitchReceipt{}, err
	}
	m.modelMu.Lock()
	defer m.modelMu.Unlock()
	if m.modelDownloads[modelVariant{Model: model, Variant: variant}] {
		return ModelSwitchReceipt{}, ErrModelVariantBusy
	}
	client, supported, err := m.runtimeSDK(ctx, "openapi.v1")
	if err != nil {
		return ModelSwitchReceipt{}, err
	}
	if !definition.Legacy || variant != "quantized" {
		if err := m.configureModel(ctx, model, variant); err != nil {
			return ModelSwitchReceipt{}, err
		}
	}
	if !supported || engine != "cpu" {
		return m.startModelSwitchRPC(ctx, model, engine, variant)
	}
	_, stream, err := m.runtimeSDK(ctx, "sse.operations.v1")
	if err != nil {
		return ModelSwitchReceipt{}, err
	}
	raw, err := sdkJSON(client.SwitchModel(ctx, runtimesdk.SwitchModelRequest{
		ModelId: model, Engine: &engine, Variant: &variant,
	}, m.authorizeRuntime))
	if err != nil {
		return ModelSwitchReceipt{}, err
	}
	var accepted runtimesdk.OperationAccepted
	if err := json.Unmarshal(raw, &accepted); err != nil {
		return ModelSwitchReceipt{}, err
	}
	if accepted.OperationId == "" {
		return ModelSwitchReceipt{}, errors.New("Runtime switch receipt has no operation ID")
	}
	return ModelSwitchReceipt{OperationAccepted: &accepted, Stream: stream}, err
}

func (m *Manager) RuntimeOperation(ctx context.Context, id string, cancel bool) (json.RawMessage, error) {
	if strings.HasPrefix(id, modelSwitchRPCPrefix) {
		return m.modelSwitchRPCStatus(ctx, id, cancel)
	}
	capability := "openapi.v1"
	if cancel {
		capability = "sse.operations.v1"
	}
	client, supported, err := m.runtimeSDK(ctx, capability)
	if err != nil {
		return nil, err
	}
	if !supported {
		return nil, fmt.Errorf("Runtime does not advertise %s", capability)
	}
	if cancel {
		return sdkJSON(client.CancelOperation(ctx, id, m.authorizeRuntime))
	}
	return sdkJSON(client.GetOperation(ctx, id, m.authorizeRuntime))
}
