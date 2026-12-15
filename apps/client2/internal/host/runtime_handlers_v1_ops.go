package host

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/google/uuid"
	openapi_types "github.com/oapi-codegen/runtime/types"
	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func classifyV1WriteError(id string, err error) error {
	var rejected *RuntimeHTTPError
	uncertain := !errors.As(err, &rejected)
	if rejected != nil {
		uncertain = strings.HasSuffix(rejected.Code, "_outcome_unknown") ||
			(rejected.Code == "" && (rejected.Status == 409 || rejected.Status >= 500))
	}
	if uncertain {
		return &unconfirmedError{id, err}
	}
	return err
}

func desktopEnvelopeWithDetails(command string, summary, details any) (json.RawMessage, error) {
	return json.Marshal(map[string]any{
		"command": command,
		"status":  "ok",
		"summary": summary,
		"details": details,
	})
}

func (m *Manager) executeV1Part4aOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	capability := "openapi.v1"
	isWrite := false
	switch name {
	case "organize_audit", "organize_counter", "diary_list", "memory_show":
	case "memory_delete":
		isWrite = true
	case "memory_restore", "memory_purge", "memory_promote":
		capability = "memories.v1.lifecycle"
		isWrite = true
	case "memory_chain", "memory_tree":
		capability = "memories.v1.extended"
	case "memory_revision", "doctor":
		capability = "diagnostics.v1"
	case "capabilities":
		capability = "capabilities.v1.read"
	case "book_material", "portrait_material", "memory_material":
		capability = "materials.v1"
	case "memory_share":
		capability = "memories.v1.share"
	case "memory_export":
		capability = "memories.v1.export"
	case "organize_resort_preview":
		capability = "organize.v1.resort"
	case "organize_resort_apply":
		capability = "organize.v1.resort"
		isWrite = true
	case "agent_config":
		capability = "agent_config.v1"
	case "organize_duplicates", "organize_suggestions":
		capability = "organize.v1.analysis"
	case "organize_plan":
		capability = "organize.v1.plan"
	case "model_engine":
		capability = "models.v1.engine"
	case "model_engine_set":
		capability = "models.v1.engine"
		isWrite = true
	case "session_import_apply":
		capability = "sessions.v1.import_apply"
		isWrite = true
	case "session_import_preview":
		capability = "sessions.v1.import_preview"
	case "session_import_targets":
		capability = "sessions.v1.import_targets"
	case "diary_search", "diary_fragment":
		capability = "diary.fragments.v1"
	case "query_mark":
		capability = "query_log.mark.v1"
		isWrite = true
	default:
		return false, nil, nil
	}

	var diaryIn struct {
		Date     string `json:"date"`
		From     string `json:"from"`
		To       string `json:"to"`
		Contains string `json:"contains"`
	}
	var diaryDate string
	var chainIn struct {
		ID    string `json:"id"`
		Depth *int   `json:"depth"`
	}
	var treeIn struct {
		From    string `json:"from"`
		Depth   *int   `json:"depth"`
		Outline bool   `json:"outline"`
	}
	if name == "diary_list" {
		if len(input) > 0 {
			if err := json.Unmarshal(input, &diaryIn); err != nil {
				return true, nil, err
			}
		}
		if diaryIn.Contains != "" || (diaryIn.From != "" && diaryIn.From != diaryIn.To) || (diaryIn.From == "" && diaryIn.To != "") {
			return false, nil, nil
		}
		diaryDate = strings.TrimSpace(diaryIn.Date)
		if diaryDate == "" && diaryIn.From != "" && diaryIn.From == diaryIn.To {
			diaryDate = strings.TrimSpace(diaryIn.From)
		}
		if diaryDate == "" {
			return false, nil, nil
		}
	}
	if name == "memory_chain" && len(input) > 0 {
		if err := json.Unmarshal(input, &chainIn); err != nil {
			return true, nil, err
		}
		if chainIn.Depth != nil && (*chainIn.Depth < 1 || *chainIn.Depth > 3) {
			return false, nil, nil
		}
	}
	if name == "memory_tree" && len(input) > 0 {
		if err := json.Unmarshal(input, &treeIn); err != nil {
			return true, nil, err
		}
		if treeIn.Outline {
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
	var expectedRequestID string
	var memID string
	switch name {
	case "organize_audit":
		raw, err = sdkJSON(client.GetOrganizeAudit(ctx, nil, m.authorizeRuntime))
	case "organize_plan":
		raw, err = sdkJSON(client.GetOrganizeClassifyPlan(ctx, nil, m.authorizeRuntime))
	case "model_engine":
		raw, err = sdkJSON(client.GetModelEngine(ctx, m.authorizeRuntime))
	case "model_engine_set":
		var in struct {
			Engine           string `json:"engine"`
			Model            string `json:"model"`
			ExpectedRevision string `json:"expected_revision"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		body := runtimesdk.SetModelEngineJSONRequestBody{}
		if v := strings.TrimSpace(in.Engine); v != "" {
			body.Engine = &v
		}
		if v := strings.TrimSpace(in.Model); v != "" {
			body.Model = &v
		}
		if v := strings.TrimSpace(in.ExpectedRevision); v != "" {
			body.ExpectedRevision = &v
		}
		raw, err = sdkJSON(client.SetModelEngine(ctx, body, m.authorizeRuntime))
	case "session_import_preview":
		var in struct {
			ID    string `json:"id"`
			Since string `json:"since"`
			Cwd   string `json:"cwd"`
			Model string `json:"model"`
			Limit *int   `json:"limit"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		params := &runtimesdk.PreviewSessionImportParams{Limit: in.Limit}
		if v := strings.TrimSpace(in.ID); v != "" {
			params.Id = &v
		}
		if v := strings.TrimSpace(in.Since); v != "" {
			params.Since = &v
		}
		if v := strings.TrimSpace(in.Cwd); v != "" {
			params.Cwd = &v
		}
		if v := strings.TrimSpace(in.Model); v != "" {
			params.Model = &v
		}
		raw, err = sdkJSON(client.PreviewSessionImport(ctx, params, m.authorizeRuntime))
	case "session_import_apply":
		var in struct {
			ID    string `json:"id"`
			Since string `json:"since"`
			Cwd   string `json:"cwd"`
			Model string `json:"model"`
			Limit *int   `json:"limit"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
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
		raw, err = sdkJSON(client.ApplySessionImport(ctx, body, m.authorizeRuntime))
	case "session_import_targets":
		raw, err = sdkJSON(client.ListSessionImportTargets(ctx, m.authorizeRuntime))
	case "organize_counter":
		raw, err = sdkJSON(client.GetResortStatus(ctx, nil, m.authorizeRuntime))
	case "diary_list":
		parsed, parseErr := time.Parse("2006-01-02", diaryDate)
		if parseErr != nil {
			return true, nil, parseErr
		}
		d := openapi_types.Date{Time: parsed}
		params := &runtimesdk.ListDiaryEntriesParams{Date: &d}
		raw, err = sdkJSON(client.ListDiaryEntries(ctx, params, m.authorizeRuntime))
	case "memory_show", "memory_delete", "memory_restore", "memory_purge", "memory_promote":
		var in struct {
			ID string `json:"id"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		memID = strings.TrimSpace(in.ID)
		if memID == "" {
			return true, nil, errors.New(name + " requires id")
		}
		switch name {
		case "memory_show":
			raw, err = sdkJSON(client.GetMemory(ctx, memID, m.authorizeRuntime))
		case "memory_delete":
			raw, err = sdkJSON(client.DeleteMemory(ctx, memID, m.authorizeRuntime))
		case "memory_restore":
			raw, err = sdkJSON(client.RestoreMemory(ctx, memID, m.authorizeRuntime))
		case "memory_purge":
			raw, err = sdkJSON(client.PurgeMemory(ctx, memID, m.authorizeRuntime))
		case "memory_promote":
			raw, err = sdkJSON(client.PromoteMemory(ctx, memID, m.authorizeRuntime))
		}
	case "agent_config":
		raw, err = sdkJSON(client.GetAgentConfig(ctx, nil, m.authorizeRuntime))
	case "memory_chain":
		memID = strings.TrimSpace(chainIn.ID)
		if memID == "" {
			return true, nil, errors.New("memory_chain requires id")
		}
		var params *runtimesdk.GetMemoryChainParams
		if chainIn.Depth != nil {
			params = &runtimesdk.GetMemoryChainParams{Depth: chainIn.Depth}
		}
		raw, err = sdkJSON(client.GetMemoryChain(ctx, memID, params, m.authorizeRuntime))
	case "memory_tree":
		var params *runtimesdk.GetMemoryTreeParams
		if strings.TrimSpace(treeIn.From) != "" || (treeIn.Depth != nil && *treeIn.Depth > 0) {
			params = &runtimesdk.GetMemoryTreeParams{}
			if strings.TrimSpace(treeIn.From) != "" {
				from := strings.TrimSpace(treeIn.From)
				params.From = &from
			}
			if treeIn.Depth != nil && *treeIn.Depth > 0 {
				params.Depth = treeIn.Depth
			}
		}
		raw, err = sdkJSON(client.GetMemoryTree(ctx, params, m.authorizeRuntime))
	case "diary_search":
		var in struct {
			Query    string `json:"query"`
			Limit    int    `json:"limit"`
			MaxChars int    `json:"max_chars"`
			Mode     string `json:"mode"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		if strings.TrimSpace(in.Query) == "" {
			return true, nil, errors.New("diary_search requires a query")
		}
		params := &runtimesdk.SearchDiaryFragmentsParams{Query: in.Query}
		if in.Limit > 0 {
			params.Limit = &in.Limit
		}
		if in.MaxChars > 0 {
			params.MaxChars = &in.MaxChars
		}
		if in.Mode != "" {
			mode := runtimesdk.SearchDiaryFragmentsParamsMode(in.Mode)
			params.Mode = &mode
		}
		raw, err = sdkJSON(client.SearchDiaryFragments(ctx, params, m.authorizeRuntime))
	case "diary_fragment":
		var in struct {
			SourceID   string `json:"source_id"`
			FragmentID string `json:"fragment_id"`
			Neighbors  *int   `json:"neighbors"`
			MaxChars   int    `json:"max_chars"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		if strings.TrimSpace(in.SourceID) == "" || strings.TrimSpace(in.FragmentID) == "" {
			return true, nil, errors.New("diary_fragment requires source_id and fragment_id")
		}
		params := &runtimesdk.GetDiaryFragmentParams{
			SourceId:   in.SourceID,
			FragmentId: in.FragmentID,
			Neighbors:  in.Neighbors,
		}
		if in.MaxChars > 0 {
			params.MaxChars = &in.MaxChars
		}
		raw, err = sdkJSON(client.GetDiaryFragment(ctx, params, m.authorizeRuntime))
	case "query_mark":
		var in struct {
			IDs  string `json:"ids"`
			Good bool   `json:"good"`
			Bad  bool   `json:"bad"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		if in.Good == in.Bad {
			return true, nil, errors.New("query_mark requires exactly one of good or bad")
		}
		ids := strings.FieldsFunc(in.IDs, func(r rune) bool {
			return r == ',' || r == ' ' || r == '\t' || r == '\n' || r == '\r'
		})
		if len(ids) == 0 {
			return true, nil, errors.New("query_mark requires at least one id")
		}
		reqID := uuid.New()
		expectedRequestID = reqID.String()
		body := runtimesdk.MarkQueryLogJSONRequestBody{
			Good:      in.Good,
			Ids:       ids,
			RequestId: reqID,
			Source:    runtimesdk.Human,
		}
		raw, err = sdkJSON(client.MarkQueryLog(ctx, body, m.authorizeRuntime))
	case "memory_revision":
		raw, err = sdkJSON(client.GetMemoryRevision(ctx, m.authorizeRuntime))
	case "capabilities":
		raw, err = sdkJSON(client.GetCapabilities(ctx, m.authorizeRuntime))
	case "doctor":
		var in struct {
			Remote *bool `json:"remote"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		var params *runtimesdk.GetDoctorParams
		if in.Remote != nil {
			params = &runtimesdk.GetDoctorParams{Remote: in.Remote}
		}
		raw, err = sdkJSON(client.GetDoctor(ctx, params, m.authorizeRuntime))
	case "book_material":
		var in struct {
			Root string `json:"root"`
		}
		if err = json.Unmarshal(input, &in); err != nil {
			return true, nil, err
		}
		raw, err = sdkJSON(client.GetBookMaterial(ctx, &runtimesdk.GetBookMaterialParams{Root: strings.TrimSpace(in.Root)}, m.authorizeRuntime))
	case "memory_share":
		var in struct {
			Root string `json:"root"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		raw, err = sdkJSON(client.ShareMemorySubtree(ctx, &runtimesdk.ShareMemorySubtreeParams{Root: strings.TrimSpace(in.Root)}, m.authorizeRuntime))
	case "memory_export":
		var in struct {
			Path string `json:"path"`
		}
		if err = json.Unmarshal(input, &in); err != nil {
			return true, nil, err
		}
		exportPath := strings.TrimSpace(in.Path)
		if exportPath == "" {
			return true, nil, errors.New("memory_export requires path")
		}
		if info, statErr := os.Stat(filepath.Dir(exportPath)); statErr != nil || !info.IsDir() {
			return true, nil, errors.New("memory_export output directory does not exist")
		}
		raw, err = sdkJSON(client.ExportMemories(ctx, nil, m.authorizeRuntime))
		if err == nil {
			var body struct {
				Exported *int             `json:"exported"`
				Items    []map[string]any `json:"items"`
			}
			if uErr := json.Unmarshal(raw, &body); uErr != nil || body.Exported == nil || body.Items == nil || *body.Exported != len(body.Items) {
				return true, nil, errors.New("Runtime memory_export response is incomplete")
			}
			indented, iErr := json.MarshalIndent(body.Items, "", "  ")
			if iErr != nil {
				return true, nil, iErr
			}
			file, cErr := os.CreateTemp(filepath.Dir(exportPath), ".memory-export-*")
			if cErr != nil {
				return true, nil, cErr
			}
			defer os.Remove(file.Name())
			_, writeErr := file.Write(indented)
			if wErr := errors.Join(writeErr, file.Sync(), file.Close()); wErr != nil {
				return true, nil, wErr
			}
			if rErr := os.Rename(file.Name(), exportPath); rErr != nil {
				return true, nil, rErr
			}
			envelope, envErr := desktopEnvelope("export", map[string]any{"exported": *body.Exported, "path": exportPath})
			return true, envelope, envErr
		}
	case "portrait_material":
		var in struct {
			Limit *int `json:"limit"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		if in.Limit != nil && *in.Limit == 0 {
			return false, nil, nil
		}
		limit := 40
		if in.Limit != nil {
			limit = *in.Limit
		}
		raw, err = sdkJSON(client.GetPortraitMaterial(ctx, &runtimesdk.GetPortraitMaterialParams{Limit: &limit}, m.authorizeRuntime))
	case "memory_material":
		var in struct {
			Root string `json:"root"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		root := strings.TrimSpace(in.Root)
		if root == "" {
			return false, nil, nil
		}
		raw, err = sdkJSON(client.GetTreeMaterial(ctx, &runtimesdk.GetTreeMaterialParams{Root: root}, m.authorizeRuntime))
	case "organize_duplicates":
		var in struct {
			Min *float32 `json:"min"`
			Top *int     `json:"top"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		var params *runtimesdk.GetOrganizeDuplicatesParams
		if in.Min != nil || in.Top != nil {
			params = &runtimesdk.GetOrganizeDuplicatesParams{Min: in.Min, Top: in.Top}
		}
		raw, err = sdkJSON(client.GetOrganizeDuplicates(ctx, params, m.authorizeRuntime))
	case "organize_suggestions":
		var in struct {
			Top *int `json:"top"`
		}
		if len(input) > 0 {
			if err = json.Unmarshal(input, &in); err != nil {
				return true, nil, err
			}
		}
		var params *runtimesdk.GetOrganizeTreeCureParams
		if in.Top != nil {
			params = &runtimesdk.GetOrganizeTreeCureParams{Top: in.Top}
		}
		raw, err = sdkJSON(client.GetOrganizeTreeCure(ctx, params, m.authorizeRuntime))
	case "organize_resort_preview", "organize_resort_apply":
		var in struct {
			Spec json.RawMessage `json:"spec"`
		}
		if err = json.Unmarshal(input, &in); err != nil {
			return true, nil, err
		}
		specBytes := in.Spec
		if len(specBytes) > 0 && specBytes[0] == '"' {
			var specStr string
			if err = json.Unmarshal(specBytes, &specStr); err != nil {
				return true, nil, err
			}
			specBytes = []byte(specStr)
		}
		var spec struct {
			Ops []runtimesdk.ResortOp `json:"ops"`
		}
		if err = json.Unmarshal(specBytes, &spec); err != nil {
			return true, nil, err
		}
		for _, op := range spec.Ops {
			if strings.TrimSpace(op.Parent) == "" {
				return false, nil, nil
			}
		}
		body := runtimesdk.ResortRequest{Ops: spec.Ops}
		if name == "organize_resort_apply" {
			raw, err = sdkJSON(client.ApplyOrganizeResort(ctx, body, m.authorizeRuntime))
		} else {
			raw, err = sdkJSON(client.PreviewOrganizeResort(ctx, body, m.authorizeRuntime))
		}
	}

	if err != nil {
		if isWrite {
			return true, raw, classifyV1WriteError(id, err)
		}
		return true, raw, err
	}

	switch name {
	case "query_mark":
		var receipt struct {
			RequestID string `json:"request_id"`
			Revision  *int   `json:"revision"`
		}
		if err := json.Unmarshal(raw, &receipt); err != nil || receipt.RequestID != expectedRequestID || receipt.Revision == nil || *receipt.Revision < 0 {
			return true, raw, &unconfirmedError{id, errors.New("Runtime query_mark receipt is invalid or mismatched")}
		}
	case "memory_show":
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"id": memID}, map[string]json.RawMessage{"entry": raw})
		return true, envelope, envErr
	case "agent_config", "organize_resort_preview", "organize_resort_apply":
		envelope, envErr := desktopEnvelope("resort", raw)
		if name == "agent_config" {
			envelope, envErr = desktopEnvelope("agent-config", raw)
		}
		return true, envelope, envErr
	case "memory_chain":
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"id": memID}, raw)
		return true, envelope, envErr
	case "memory_tree", "book_material", "portrait_material", "memory_material", "memory_share", "organize_duplicates", "organize_suggestions", "organize_plan":
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{}, raw)
		return true, envelope, envErr
	case "doctor":
		return true, raw, nil
	case "model_engine", "model_engine_set":
		envelope, envErr := desktopEnvelope("model", raw)
		return true, envelope, envErr
	case "session_import_preview":
		var body struct {
			Scanned         int               `json:"scanned"`
			Pending         int               `json:"pending"`
			SkippedImported int               `json:"skipped_imported"`
			DeferredByLimit int               `json:"deferred_by_limit"`
			ByPlatform      []json.RawMessage `json:"by_platform"`
			Sessions        []json.RawMessage `json:"sessions"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.ByPlatform == nil || body.Sessions == nil || body.Pending != len(body.Sessions) {
			return true, nil, errors.New("Runtime session_import_preview response is incomplete")
		}
		envelope, envErr := desktopEnvelopeWithDetails("extract", map[string]any{
			"dry_run": true, "scanned": body.Scanned, "pending": body.Pending,
			"skipped_imported": body.SkippedImported, "deferred_by_limit": body.DeferredByLimit, "by_platform": body.ByPlatform,
		}, map[string]any{"sessions": body.Sessions})
		return true, envelope, envErr
	case "session_import_apply":
		var body struct {
			Imported          int               `json:"imported"`
			Scanned           int               `json:"scanned"`
			SkippedImported   int               `json:"skipped_imported"`
			DeferredByLimit   int               `json:"deferred_by_limit"`
			NoInstalledStores bool              `json:"no_installed_stores"`
			ByPlatform        []json.RawMessage `json:"by_platform"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.ByPlatform == nil {
			return true, nil, errors.New("Runtime session_import_apply response is incomplete")
		}
		status := "ok"
		summary := map[string]any{
			"imported":          body.Imported,
			"scanned":           body.Scanned,
			"deferred_by_limit": body.DeferredByLimit,
			"by_platform":       body.ByPlatform,
		}
		if body.NoInstalledStores {
			status = "skip"
			summary = map[string]any{"reason": "no installed session stores detected"}
		} else if body.Imported == 0 {
			status = "skip"
			summary = map[string]any{
				"imported":          0,
				"scanned":           body.Scanned,
				"skipped_imported":  body.SkippedImported,
				"deferred_by_limit": body.DeferredByLimit,
			}
		}
		envelope, envErr := json.Marshal(map[string]any{
			"command": "extract",
			"status":  status,
			"summary": summary,
			"details": map[string]any{},
		})
		return true, envelope, envErr
	case "session_import_targets":
		var body struct {
			Count     int               `json:"count"`
			Installed int               `json:"installed"`
			Targets   []json.RawMessage `json:"targets"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.Targets == nil {
			return true, nil, errors.New("Runtime session_import_targets response is incomplete")
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"count": body.Count, "installed": body.Installed}, body.Targets)
		return true, envelope, envErr
	case "diary_list":
		var body struct {
			Entries []json.RawMessage `json:"entries"`
		}
		if err := json.Unmarshal(raw, &body); err != nil || body.Entries == nil {
			return true, nil, errors.New("Runtime diary_list response is incomplete")
		}
		envelope, envErr := desktopEnvelopeWithDetails(name, map[string]any{"count": len(body.Entries)}, body.Entries)
		return true, envelope, envErr
	}
	envelope, envErr := desktopEnvelope(name, raw)
	return true, envelope, envErr
}
