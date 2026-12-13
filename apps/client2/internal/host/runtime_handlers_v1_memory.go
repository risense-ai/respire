package host

import (
	"context"
	"encoding/json"
	"errors"
	"strings"

	"github.com/oapi-codegen/nullable"
	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func splitCSV(raw string) []string {
	parts := strings.Split(raw, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if t := strings.TrimSpace(p); t != "" {
			out = append(out, t)
		}
	}
	return out
}

func (m *Manager) executeV1MemoryOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	capability := "openapi.v1"
	isWrite := false
	switch name {
	case "memory_search":
	case "memory_create", "memory_update":
		isWrite = true
	case "memory_candidates":
		capability = "memories.v1.extended"
	default:
		return false, nil, nil
	}

	var createIn struct {
		Content    string `json:"content"`
		Title      string `json:"title"`
		Type       string `json:"type"`
		Tags       string `json:"tags"`
		Parent     string `json:"parent"`
		Project    string `json:"project"`
		Importance string `json:"importance"`
		MergeIDs   string `json:"merge_ids"`
		Supersedes string `json:"supersedes"`
		SeeAlso    string `json:"see_also"`
		Force      bool   `json:"force"`
	}
	var searchIn struct {
		Query   string `json:"query"`
		Limit   int    `json:"limit"`
		Type    string `json:"type"`
		Project string `json:"project"`
		Mode    string `json:"mode"`
		Titles  bool   `json:"titles"`
	}
	if name == "memory_create" && len(input) > 0 {
		if err := json.Unmarshal(input, &createIn); err != nil {
			return true, nil, err
		}
		if strings.TrimSpace(createIn.MergeIDs) != "" || createIn.Force {
			return false, nil, nil
		}
	}
	if name == "memory_search" && len(input) > 0 {
		if err := json.Unmarshal(input, &searchIn); err != nil {
			return true, nil, err
		}
		if strings.TrimSpace(searchIn.Mode) != "" || searchIn.Titles {
			return false, nil, nil
		}
	}

	client, supported, err := m.runtimeSDK(ctx, capability)
	if err != nil {
		return supported, nil, err
	}
	if !supported {
		return false, nil, nil
	}
	if err := m.markV1Operation(id, ""); err != nil {
		return true, nil, err
	}

	var raw json.RawMessage
	var memID string
	switch name {
	case "memory_create":
		if strings.TrimSpace(createIn.Content) == "" {
			return true, nil, errors.New("memory_create requires content")
		}
		body := runtimesdk.CreateMemoryJSONRequestBody{
			Content:        createIn.Content,
			OperationId:    &id,
			IdempotencyKey: &id,
		}
		if t := strings.TrimSpace(createIn.Title); t != "" {
			body.Title = &t
		}
		if c := strings.TrimSpace(createIn.Type); c != "" {
			body.Category = &c
		}
		if tags := splitCSV(createIn.Tags); len(tags) > 0 {
			body.Tags = &tags
		}
		if p := strings.TrimSpace(createIn.Parent); p != "" {
			body.ParentId = nullable.NewNullableWithValue(p)
		}
		if pr := strings.TrimSpace(createIn.Project); pr != "" {
			body.Project = &pr
		}
		if imp := strings.TrimSpace(createIn.Importance); imp != "" {
			v := runtimesdk.CreateMemoryRequestImportance(imp)
			body.Importance = &v
		}
		if sup := strings.TrimSpace(createIn.Supersedes); sup != "" {
			body.Supersedes = &sup
		}
		if sa := splitCSV(createIn.SeeAlso); len(sa) > 0 {
			body.SeeAlso = &sa
		}
		raw, err = sdkJSON(client.CreateMemory(ctx, body, m.authorizeRuntime))
	case "memory_update":
		var in struct {
			ID         string `json:"id"`
			Title      string `json:"title"`
			Content    string `json:"content"`
			Kind       string `json:"kind"`
			Tags       string `json:"tags"`
			Importance string `json:"importance"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		memID = strings.TrimSpace(in.ID)
		if memID == "" {
			return true, nil, errors.New("memory_update requires id")
		}
		body := runtimesdk.UpdateMemoryJSONRequestBody{
			OperationId:    &id,
			IdempotencyKey: &id,
		}
		if t := strings.TrimSpace(in.Title); t != "" {
			body.Title = &t
		}
		if c := strings.TrimSpace(in.Content); c != "" {
			body.Content = &c
		}
		if k := strings.TrimSpace(in.Kind); k != "" {
			v := runtimesdk.MemoryKind(k)
			body.Category = &v
		}
		if tags := splitCSV(in.Tags); len(tags) > 0 {
			body.Tags = &tags
		}
		if imp := strings.TrimSpace(in.Importance); imp != "" {
			v := runtimesdk.UpdateMemoryRequestImportance(imp)
			body.Importance = &v
		}
		raw, err = sdkJSON(client.UpdateMemory(ctx, memID, body, m.authorizeRuntime))
	case "memory_candidates":
		var in struct {
			Content string `json:"content"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		if strings.TrimSpace(in.Content) == "" {
			return true, nil, errors.New("memory_candidates requires content")
		}
		body := runtimesdk.GetMemoryCandidatesJSONRequestBody{Content: in.Content}
		raw, err = sdkJSON(client.GetMemoryCandidates(ctx, body, m.authorizeRuntime))
	case "memory_search":
		if strings.TrimSpace(searchIn.Query) == "" {
			return true, nil, errors.New("memory_search requires query")
		}
		body := runtimesdk.RecallMemoriesJSONRequestBody{Query: searchIn.Query}
		if searchIn.Limit > 0 {
			body.TopK = &searchIn.Limit
		}
		if tp := strings.TrimSpace(searchIn.Type); tp != "" {
			v := runtimesdk.MemoryKind(tp)
			body.Type = &v
		}
		if pr := strings.TrimSpace(searchIn.Project); pr != "" {
			body.Project = &pr
		}
		raw, err = sdkJSON(client.RecallMemories(ctx, body, m.authorizeRuntime))
	}

	if err != nil {
		if isWrite {
			return true, raw, classifyV1WriteError(id, err)
		}
		return true, raw, err
	}

	switch name {
	case "memory_create":
		var receipt struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &receipt); err != nil || strings.TrimSpace(receipt.ID) == "" {
			return true, raw, &unconfirmedError{id, errors.New("Runtime memory_create receipt has no id")}
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"id": receipt.ID, "action": "created"}, map[string]json.RawMessage{"entry": raw})
		return true, envelope, envErr
	case "memory_update":
		var receipt struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &receipt); err != nil || receipt.ID != memID {
			return true, raw, &unconfirmedError{id, errors.New("Runtime memory_update receipt is invalid or mismatched")}
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"id": memID, "action": "updated"}, map[string]json.RawMessage{"entry": raw})
		return true, envelope, envErr
	case "memory_candidates":
		var body struct {
			Merge  []json.RawMessage `json:"merge"`
			Parent []json.RawMessage `json:"parent"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.Merge == nil || body.Parent == nil {
			return true, nil, errors.New("Runtime memory_candidates response is incomplete")
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{}, raw)
		return true, envelope, envErr
	case "memory_search":
		var body struct {
			Hits []json.RawMessage `json:"hits"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.Hits == nil {
			return true, nil, errors.New("Runtime memory_search response is incomplete")
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"count": len(body.Hits)}, body.Hits)
		return true, envelope, envErr
	}
	return true, raw, nil
}
