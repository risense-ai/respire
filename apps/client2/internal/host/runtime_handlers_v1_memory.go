package host

import (
	"context"
	"encoding/json"
	"errors"
	"strings"

	"github.com/oapi-codegen/nullable"
	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

const maxListMemoriesPageSize = 200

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

type memoryCreateInput struct {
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

func (m *Manager) executeV1MemoryOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	capability := "openapi.v1"
	isWrite := false
	switch name {
	case "memory_list", "memory_search":
	case "memory_create", "memory_update", "memory_attach":
		isWrite = true
	case "memory_candidates":
		capability = "memories.v1.extended"
	default:
		return false, nil, nil
	}

	var createIn memoryCreateInput
	var listIn struct {
		Limit       int    `json:"limit"`
		Since       string `json:"since"`
		SinceResort bool   `json:"since_resort"`
		Metadata    bool   `json:"metadata"`
	}
	var attachIn struct {
		ID     string `json:"id"`
		Parent string `json:"parent"`
	}
	var searchIn struct {
		Query   string `json:"query"`
		Limit   int    `json:"limit"`
		Type    string `json:"type"`
		Project string `json:"project"`
		Mode    string `json:"mode"`
		Titles  bool   `json:"titles"`
	}
	if name == "memory_list" && len(input) > 0 {
		if err := json.Unmarshal(input, &listIn); err != nil {
			return true, nil, err
		}
		if strings.TrimSpace(listIn.Since) != "" || listIn.SinceResort {
			return false, nil, nil
		}
	}
	if name == "memory_attach" && len(input) > 0 {
		if err := json.Unmarshal(input, &attachIn); err != nil {
			return true, nil, err
		}
		if strings.TrimSpace(attachIn.Parent) == "" {
			return false, nil, nil
		}
	}
	if name == "memory_create" && len(input) > 0 {
		if err := json.Unmarshal(input, &createIn); err != nil {
			return true, nil, err
		}
		if createIn.Force {
			return false, nil, nil
		}
		if strings.TrimSpace(createIn.MergeIDs) != "" {
			capability = "memories.v1.extended"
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
	case "memory_list":
		return m.executeV1MemoryList(ctx, client, listIn.Limit)
	case "memory_create":
		if strings.TrimSpace(createIn.Content) == "" {
			return true, nil, errors.New("memory_create requires content")
		}
		if strings.TrimSpace(createIn.MergeIDs) != "" {
			if strings.TrimSpace(createIn.Supersedes) != "" || strings.TrimSpace(createIn.SeeAlso) != "" {
				return true, nil, errors.New("memory_create merge_ids cannot be combined with supersedes or see_also")
			}
			ids := splitCSV(createIn.MergeIDs)
			if len(ids) == 0 {
				return true, nil, errors.New("memory_create merge_ids requires at least one id")
			}
			raw, err = m.mergeV1Memories(ctx, client, id, ids, createIn)
		} else {
			raw, err = m.createV1Memory(ctx, client, id, createIn)
		}
	case "memory_attach":
		memID = strings.TrimSpace(attachIn.ID)
		if memID == "" {
			return true, nil, errors.New("memory_attach requires id")
		}
		parent := strings.TrimSpace(attachIn.Parent)
		body := runtimesdk.UpdateMemoryJSONRequestBody{
			ParentId:       &parent,
			OperationId:    &id,
			IdempotencyKey: &id,
		}
		raw, err = sdkJSON(client.UpdateMemory(ctx, memID, nil, body, m.authorizeRuntime))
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
		raw, err = sdkJSON(client.UpdateMemory(ctx, memID, nil, body, m.authorizeRuntime))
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
		action := "created"
		if strings.TrimSpace(createIn.MergeIDs) != "" {
			action = "merged"
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"id": receipt.ID, "action": action}, map[string]json.RawMessage{"entry": raw})
		return true, envelope, envErr
	case "memory_update", "memory_attach":
		var receipt struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &receipt); err != nil || receipt.ID != memID {
			return true, raw, &unconfirmedError{id, errors.New("Runtime " + name + " receipt is invalid or mismatched")}
		}
		summary := map[string]any{"id": memID, "action": "updated"}
		if name == "memory_attach" {
			summary["parent"] = strings.TrimSpace(attachIn.Parent)
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, summary, map[string]json.RawMessage{"entry": raw})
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

func (m *Manager) executeV1MemoryList(ctx context.Context, client *runtimesdk.Client, limit int) (bool, json.RawMessage, error) {
	allItems := []json.RawMessage{}
	var cursor *string
	seenCursors := map[string]bool{}
	for {
		pageSize := maxListMemoriesPageSize
		if limit > 0 {
			remaining := limit - len(allItems)
			if remaining <= 0 {
				break
			}
			if remaining < pageSize {
				pageSize = remaining
			}
		}
		params := &runtimesdk.ListMemoriesParams{Limit: &pageSize, Cursor: cursor}
		raw, err := sdkJSON(client.ListMemories(ctx, params, m.authorizeRuntime))
		if err != nil {
			return true, raw, err
		}
		var page struct {
			Items      []json.RawMessage `json:"items"`
			NextCursor *string           `json:"next_cursor"`
		}
		if err := json.Unmarshal(raw, &page); err != nil || page.Items == nil {
			return true, nil, errors.New("Runtime memory_list response is incomplete")
		}
		allItems = append(allItems, page.Items...)
		if page.NextCursor == nil || *page.NextCursor == "" || (limit > 0 && len(allItems) >= limit) {
			break
		}
		if seenCursors[*page.NextCursor] {
			return true, nil, errors.New("Runtime memory_list returned a repeating cursor")
		}
		seenCursors[*page.NextCursor] = true
		next := *page.NextCursor
		cursor = &next
	}
	envelope, envErr := desktopEnvelopeWithDetails("memory_list", map[string]any{"count": len(allItems)}, allItems)
	return true, envelope, envErr
}

func (m *Manager) createV1Memory(ctx context.Context, client *runtimesdk.Client, id string, in memoryCreateInput) (json.RawMessage, error) {
	body := runtimesdk.CreateMemoryJSONRequestBody{
		Content:        in.Content,
		OperationId:    &id,
		IdempotencyKey: &id,
	}
	if t := strings.TrimSpace(in.Title); t != "" {
		body.Title = &t
	}
	if c := strings.TrimSpace(in.Type); c != "" {
		body.Category = &c
	}
	if tags := splitCSV(in.Tags); len(tags) > 0 {
		body.Tags = &tags
	}
	if p := strings.TrimSpace(in.Parent); p != "" {
		body.ParentId = nullable.NewNullableWithValue(p)
	}
	if pr := strings.TrimSpace(in.Project); pr != "" {
		body.Project = &pr
	}
	if imp := strings.TrimSpace(in.Importance); imp != "" {
		v := runtimesdk.CreateMemoryRequestImportance(imp)
		body.Importance = &v
	}
	if sup := strings.TrimSpace(in.Supersedes); sup != "" {
		body.Supersedes = &sup
	}
	if sa := splitCSV(in.SeeAlso); len(sa) > 0 {
		body.SeeAlso = &sa
	}
	return sdkJSON(client.CreateMemory(ctx, nil, body, m.authorizeRuntime))
}

func (m *Manager) mergeV1Memories(ctx context.Context, client *runtimesdk.Client, id string, ids []string, in memoryCreateInput) (json.RawMessage, error) {
	body := runtimesdk.MergeMemoriesJSONRequestBody{
		Content:        in.Content,
		Ids:            ids,
		OperationId:    &id,
		IdempotencyKey: &id,
	}
	if t := strings.TrimSpace(in.Title); t != "" {
		body.Title = &t
	}
	if c := strings.TrimSpace(in.Type); c != "" {
		v := runtimesdk.MemoryKind(c)
		body.Category = &v
	}
	if tags := splitCSV(in.Tags); len(tags) > 0 {
		body.Tags = &tags
	}
	if p := strings.TrimSpace(in.Parent); p != "" {
		body.ParentId = nullable.NewNullableWithValue(p)
	}
	if pr := strings.TrimSpace(in.Project); pr != "" {
		body.Project = &pr
	}
	if imp := strings.TrimSpace(in.Importance); imp != "" {
		v := runtimesdk.MergeMemoriesRequestImportance(imp)
		body.Importance = &v
	}
	return sdkJSON(client.MergeMemories(ctx, nil, body, m.authorizeRuntime))
}
