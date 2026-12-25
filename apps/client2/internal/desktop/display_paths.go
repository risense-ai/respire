package desktop

import (
	"bytes"
	"encoding/json"
	"regexp"
	"strings"

	"respire-client2/internal/host"
)

var (
	winVerbatimUNC   = regexp.MustCompile(`(?i)\\\\\?\\UNC\\`)
	winVerbatimDrive = regexp.MustCompile(`\\\\\?\\([A-Za-z]:\\)`)
	winVerbatimJSON  = []byte(`\\\\?\\`)
)

func cleanDisplayText(s string) string {
	if !strings.Contains(s, `\\?\`) {
		return s
	}
	if dos := host.WindowsDOSPath(s); dos != s && !strings.Contains(dos, `\\?\`) {
		return dos
	}
	s = winVerbatimUNC.ReplaceAllString(s, `\\`)
	return winVerbatimDrive.ReplaceAllString(s, `$1`)
}

func scrubJSONValue(v any) any {
	switch val := v.(type) {
	case string:
		return cleanDisplayText(val)
	case []any:
		for i, item := range val {
			val[i] = scrubJSONValue(item)
		}
		return val
	case map[string]any:
		for k, item := range val {
			val[k] = scrubJSONValue(item)
		}
		return val
	default:
		return v
	}
}

func scrubJSONBytes(raw json.RawMessage) json.RawMessage {
	if len(raw) == 0 || !bytes.Contains(raw, winVerbatimJSON) {
		return raw
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var v any
	if err := dec.Decode(&v); err != nil {
		return raw
	}
	out, err := json.Marshal(scrubJSONValue(v))
	if err != nil {
		return raw
	}
	return json.RawMessage(out)
}

func isSystemPathOperation(name string) bool {
	switch name {
	case "account_list", "account_use", "account_create", "account_remove",
		"space_list", "data_dir", "data_dir_set", "doctor", "agent_config",
		"session_import_preview", "session_import":
		return true
	default:
		return false
	}
}

func scrubOperationDisplay(op host.Operation) host.Operation {
	op.Error = cleanDisplayText(op.Error)
	if isSystemPathOperation(op.Name) {
		op.Envelope = scrubJSONBytes(op.Envelope)
	}
	return op
}

func scrubDesktopResult(v any) any {
	switch val := v.(type) {
	case nil:
		return nil
	case string:
		return cleanDisplayText(val)
	case host.Operation:
		return scrubOperationDisplay(val)
	case []host.Operation:
		out := make([]host.Operation, len(val))
		for i, op := range val {
			out[i] = scrubOperationDisplay(op)
		}
		return out
	case json.RawMessage:
		return scrubJSONBytes(val)
	default:
		b, err := json.Marshal(v)
		if err != nil || !bytes.Contains(b, winVerbatimJSON) {
			return v
		}
		return scrubJSONBytes(b)
	}
}
