package desktop

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"reflect"
	"strings"
)

const defaultRuntimeMCPURL = "http://127.0.0.1:15169/mcp"

type mcpStatus struct {
	Path      string `json:"path"`
	RealPath  string `json:"realPath"`
	Transport string `json:"transport"`
	State     string `json:"state"`
}

type mcpTargetSpec struct {
	format   string // "json" | "opencode" | "toml"
	relPaths []string
	rootKey  string
}

var mcpSpecs = map[string]mcpTargetSpec{
	"claude":    {format: "json", relPaths: []string{".claude.json"}, rootKey: "mcpServers"},
	"codebuddy": {format: "json", relPaths: []string{".codebuddy/mcp.json"}, rootKey: "mcpServers"},
	"workbuddy": {format: "json", relPaths: []string{".workbuddy/mcp.json"}, rootKey: "mcpServers"},
	"dsh":       {format: "json", relPaths: []string{".dsh/mcp.json"}, rootKey: "mcpServers"},
	"deepseek":  {format: "json", relPaths: []string{".deepseek/mcp.json"}, rootKey: "mcpServers"},
	"qwen":      {format: "json", relPaths: []string{".qwen/settings.json"}, rootKey: "mcpServers"},
	"grok":      {format: "json", relPaths: []string{".grok/mcp.json"}, rootKey: "mcpServers"},
	"kylinbot":  {format: "json", relPaths: []string{".kylinbot/mcp.json"}, rootKey: "mcpServers"},
	"doubao":    {format: "json", relPaths: []string{".doubao/mcp.json"}, rootKey: "mcpServers"},
	"opencode":  {format: "opencode", relPaths: []string{".config/opencode/opencode.json", ".config/opencode/opencode.jsonc"}, rootKey: "mcp"},
	"codex":     {format: "toml", relPaths: []string{".codex/config.toml"}},
}

func hasMCPSpec(id string) bool {
	_, ok := mcpSpecs[id]
	return ok
}

func promptPathsForTarget(e injectHome, id string) []string {
	var paths []string
	for _, t := range injectTargets(e) {
		if t.ID == id && t.RealPath != "" {
			paths = append(paths, t.RealPath)
		}
	}
	switch id {
	case "workbuddy":
		paths = append(paths, e.entityPath())
	case "opencode":
		dir := joinHome(e.home, ".config", "opencode")
		paths = append(paths, joinPath(dir, "opencode.json"), joinPath(dir, "opencode.jsonc"), joinPath(dir, "oh-my-openagent.json"))
	}
	return paths
}

func (e injectHome) runtimeMCPURL() string {
	if u := strings.TrimSpace(e.mcpURL); u != "" {
		return u
	}
	return defaultRuntimeMCPURL
}

func (s mcpTargetSpec) expectedFields(url string) map[string]any {
	if s.format == "opencode" {
		return map[string]any{"type": "remote", "url": url, "enabled": true}
	}
	return map[string]any{"type": "http", "url": url}
}

func (s mcpTargetSpec) paths(e injectHome) ([]string, error) {
	primary := joinHome(e.home, filepath.FromSlash(s.relPaths[0]))
	if s.format != "opencode" {
		return []string{primary}, nil
	}
	out := []string{primary}
	for _, rel := range s.relPaths[1:] {
		p := joinHome(e.home, filepath.FromSlash(rel))
		if _, err := os.Lstat(p); err == nil {
			out = append(out, p)
		} else if !os.IsNotExist(err) {
			return nil, err
		}
	}
	return out, nil
}

func checkJSONNoDupKeys(dec *json.Decoder) error {
	tok, err := dec.Token()
	if err != nil {
		return err
	}
	delim, ok := tok.(json.Delim)
	if !ok {
		return nil
	}
	switch delim {
	case '{':
		seen := map[string]struct{}{}
		for dec.More() {
			kTok, err := dec.Token()
			if err != nil {
				return err
			}
			key, ok := kTok.(string)
			if !ok {
				return fmt.Errorf("expected string key")
			}
			if _, dup := seen[key]; dup {
				return fmt.Errorf("duplicate JSON key %q", key)
			}
			seen[key] = struct{}{}
			if err := checkJSONNoDupKeys(dec); err != nil {
				return err
			}
		}
		_, err := dec.Token() // '}'
		return err
	case '[':
		for dec.More() {
			if err := checkJSONNoDupKeys(dec); err != nil {
				return err
			}
		}
		_, err := dec.Token() // ']'
		return err
	}
	return nil
}

func parseJSONObjectExact(data []byte) (map[string]any, error) {
	dupDec := json.NewDecoder(bytes.NewReader(data))
	if err := checkJSONNoDupKeys(dupDec); err != nil {
		return nil, err
	}
	if _, err := dupDec.Token(); err != io.EOF {
		return nil, fmt.Errorf("unexpected trailing JSON content")
	}

	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()
	var value map[string]any
	if err := dec.Decode(&value); err != nil {
		return nil, err
	}
	if value == nil {
		return nil, fmt.Errorf("expected JSON object")
	}
	var trailing any
	if err := dec.Decode(&trailing); err != io.EOF {
		if err == nil {
			return nil, fmt.Errorf("unexpected trailing JSON content")
		}
		return nil, fmt.Errorf("invalid trailing JSON content: %w", err)
	}
	return value, nil
}

func probeMCP(e injectHome, id string) *mcpStatus {
	spec, ok := mcpSpecs[id]
	if !ok {
		return nil
	}
	primary := joinHome(e.home, filepath.FromSlash(spec.relPaths[0]))
	status := &mcpStatus{
		Path:      displayPath(e, primary),
		RealPath:  primary,
		Transport: "http",
	}
	if spec.format == "toml" {
		status.State = probeTOMLMCP(primary, e.runtimeMCPURL())
		return status
	}
	paths, err := spec.paths(e)
	if err != nil {
		status.State = "manual"
		return status
	}
	status.State = probeJSONMCP(spec, paths, e.runtimeMCPURL())
	return status
}

func probeJSONMCP(spec mcpTargetSpec, paths []string, url string) string {
	expected := spec.expectedFields(url)
	sawAny := false
	sawEntry := false
	allFresh := true
	for _, p := range paths {
		if info, err := os.Lstat(p); err == nil && info.Mode()&os.ModeSymlink != 0 {
			return "manual"
		} else if err != nil && !os.IsNotExist(err) {
			return "manual"
		}
		data, err := os.ReadFile(p)
		if err != nil {
			if os.IsNotExist(err) {
				continue
			}
			return "manual"
		}
		sawAny = true
		cfg, err := parseJSONObjectExact(data)
		if err != nil {
			return "manual"
		}
		rawRoot, exists := cfg[spec.rootKey]
		if !exists {
			allFresh = false
			continue
		}
		rootMap, ok := rawRoot.(map[string]any)
		if !ok {
			return "manual"
		}
		rawEntry, ok := rootMap["respire"]
		if !ok {
			allFresh = false
			continue
		}
		sawEntry = true
		entryMap, ok := rawEntry.(map[string]any)
		if !ok {
			return "manual"
		}
		if !jsonEntryMatches(entryMap, expected) {
			allFresh = false
		}
	}
	if !sawAny {
		return "absent"
	}
	if !sawEntry {
		return "none"
	}
	if allFresh {
		return "fresh"
	}
	return "stale"
}

func jsonEntryMatches(entry, expected map[string]any) bool {
	if _, hasCmd := entry["command"]; hasCmd {
		return false
	}
	if _, hasArgs := entry["args"]; hasArgs {
		return false
	}
	if enabled, ok := entry["enabled"].(bool); ok && !enabled {
		return false
	}
	for k, want := range expected {
		if got, ok := entry[k]; !ok || !reflect.DeepEqual(got, want) {
			return false
		}
	}
	return true
}

type stagedWrite struct {
	path string
	data []byte
}

func prepareMCPChange(e injectHome, id string, add bool) ([]stagedWrite, error) {
	spec, ok := mcpSpecs[id]
	if !ok {
		return nil, fmt.Errorf("unknown mcp target: %s", id)
	}
	if spec.format == "toml" {
		primary := joinHome(e.home, filepath.FromSlash(spec.relPaths[0]))
		var data []byte
		var changed bool
		var err error
		if add {
			data, changed, err = prepareTOMLInstall(primary, e.runtimeMCPURL())
		} else {
			data, changed, err = prepareTOMLRemove(primary)
		}
		if err != nil || !changed {
			return nil, err
		}
		return []stagedWrite{{path: primary, data: data}}, nil
	}
	paths, err := spec.paths(e)
	if err != nil {
		return nil, err
	}
	expected := spec.expectedFields(e.runtimeMCPURL())
	var writes []stagedWrite
	for _, p := range paths {
		data, changed, err := prepareJSONMCP(p, spec.rootKey, expected, add)
		if err != nil {
			return nil, err
		}
		if changed {
			writes = append(writes, stagedWrite{path: p, data: data})
		}
	}
	return writes, nil
}

type fileSnapshot struct {
	path    string
	existed bool
	data    []byte
	mode    os.FileMode
}

var writeAtomicHook = writeAtomicFile

func captureSnapshot(path string) (fileSnapshot, error) {
	info, err := os.Lstat(path)
	if err != nil {
		if os.IsNotExist(err) {
			return fileSnapshot{path: path, existed: false}, nil
		}
		return fileSnapshot{}, err
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return fileSnapshot{}, fmt.Errorf("refusing to modify symlink %s", path)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return fileSnapshot{}, err
	}
	return fileSnapshot{path: path, existed: true, data: data, mode: info.Mode().Perm()}, nil
}

func writeAtomicFile(path string, data []byte, mode os.FileMode) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".respire-tmp-*")
	if err != nil {
		return err
	}
	tmpPath := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpPath)
		}
	}()
	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Chmod(mode); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpPath, path); err != nil {
		return err
	}
	cleanup = false
	return nil
}

func restoreSnapshots(snaps []fileSnapshot) error {
	var errs []error
	for i := len(snaps) - 1; i >= 0; i-- {
		s := snaps[i]
		if !s.existed {
			if err := os.Remove(s.path); err != nil && !os.IsNotExist(err) {
				errs = append(errs, fmt.Errorf("rollback remove %s: %w", s.path, err))
			}
			continue
		}
		mode := s.mode
		if mode == 0 {
			mode = 0o644
		}
		if err := writeAtomicHook(s.path, s.data, mode); err != nil {
			errs = append(errs, fmt.Errorf("rollback restore %s: %w", s.path, err))
		}
	}
	return errors.Join(errs...)
}

func commitStagedWrites(writes []stagedWrite) (bool, error) {
	if len(writes) == 0 {
		return false, nil
	}
	snaps := make([]fileSnapshot, 0, len(writes))
	for _, w := range writes {
		snap, err := captureSnapshot(w.path)
		if err != nil {
			return false, err
		}
		snaps = append(snaps, snap)
	}
	for i, w := range writes {
		mode := snaps[i].mode
		if mode == 0 {
			mode = 0o644
		}
		if err := writeAtomicHook(w.path, w.data, mode); err != nil {
			return false, errors.Join(err, restoreSnapshots(snaps[:i+1]))
		}
	}
	return true, nil
}

func installMCP(e injectHome, id string) (bool, error) {
	writes, err := prepareMCPChange(e, id, true)
	if err != nil {
		return false, err
	}
	return commitStagedWrites(writes)
}

func removeMCP(e injectHome, id string) (bool, error) {
	writes, err := prepareMCPChange(e, id, false)
	if err != nil {
		return false, err
	}
	return commitStagedWrites(writes)
}

func prepareJSONMCP(path, rootKey string, expected map[string]any, add bool) ([]byte, bool, error) {
	if info, err := os.Lstat(path); err == nil && info.Mode()&os.ModeSymlink != 0 {
		return nil, false, fmt.Errorf("refusing to modify symlink %s", path)
	} else if err != nil && !os.IsNotExist(err) {
		return nil, false, err
	}
	var cfg map[string]any
	beforeBytes, err := os.ReadFile(path)
	if err != nil {
		if !os.IsNotExist(err) {
			return nil, false, err
		}
		if !add {
			return nil, false, nil
		}
		cfg = map[string]any{}
	} else {
		cfg, err = parseJSONObjectExact(beforeBytes)
		if err != nil {
			return nil, false, fmt.Errorf("invalid JSON in %s: %w", path, err)
		}
	}

	var rootMap map[string]any
	if rawRoot, exists := cfg[rootKey]; exists {
		var ok bool
		rootMap, ok = rawRoot.(map[string]any)
		if !ok {
			return nil, false, fmt.Errorf("%s field %q is not a JSON object", path, rootKey)
		}
	} else {
		if !add {
			return nil, false, nil
		}
		rootMap = map[string]any{}
		cfg[rootKey] = rootMap
	}

	if add {
		var entry map[string]any
		if cur, exists := rootMap["respire"]; exists {
			var ok bool
			entry, ok = cur.(map[string]any)
			if !ok {
				return nil, false, fmt.Errorf("%s field %s.respire is not a JSON object", path, rootKey)
			}
			if jsonEntryMatches(entry, expected) {
				return nil, false, nil
			}
		} else {
			entry = map[string]any{}
		}
		delete(entry, "command")
		delete(entry, "args")
		if enabled, ok := entry["enabled"].(bool); ok && !enabled {
			delete(entry, "enabled")
		}
		for k, v := range expected {
			entry[k] = v
		}
		rootMap["respire"] = entry
	} else {
		cur, exists := rootMap["respire"]
		if !exists {
			return nil, false, nil
		}
		if _, ok := cur.(map[string]any); !ok {
			return nil, false, fmt.Errorf("%s field %s.respire is not a JSON object", path, rootKey)
		}
		delete(rootMap, "respire")
	}

	data, err := jsonPretty(cfg)
	if err != nil {
		return nil, false, err
	}
	return data, true, nil
}
