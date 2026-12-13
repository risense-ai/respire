package host

import (
	"context"
	"encoding/json"
	"errors"
	"strings"

	"github.com/google/uuid"
	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
)

func (m *Manager) executeV1Part4aOperation(ctx context.Context, name, id string, input json.RawMessage) (bool, json.RawMessage, error) {
	capability := "openapi.v1"
	isWrite := false
	switch name {
	case "organize_audit", "organize_counter":
	case "diary_search", "diary_fragment":
		capability = "diary.fragments.v1"
	case "query_mark":
		capability = "query_log.mark.v1"
		isWrite = true
	default:
		return false, nil, nil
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
	switch name {
	case "organize_audit":
		raw, err = sdkJSON(client.GetOrganizeAudit(ctx, nil, m.authorizeRuntime))
	case "organize_counter":
		raw, err = sdkJSON(client.GetResortStatus(ctx, nil, m.authorizeRuntime))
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
	}

	if err != nil {
		if isWrite {
			var rejected *RuntimeHTTPError
			uncertain := !errors.As(err, &rejected)
			if rejected != nil {
				uncertain = strings.HasSuffix(rejected.Code, "_outcome_unknown")
			}
			if uncertain {
				return true, raw, &unconfirmedError{id, err}
			}
		}
		return true, raw, err
	}
	if name == "query_mark" {
		var receipt struct {
			RequestID string `json:"request_id"`
			Revision  *int   `json:"revision"`
		}
		if err := json.Unmarshal(raw, &receipt); err != nil || receipt.RequestID != expectedRequestID || receipt.Revision == nil || *receipt.Revision < 0 {
			return true, raw, &unconfirmedError{id, errors.New("Runtime query_mark receipt is invalid or mismatched")}
		}
	}
	envelope, err := desktopEnvelope(name, raw)
	return true, envelope, err
}
