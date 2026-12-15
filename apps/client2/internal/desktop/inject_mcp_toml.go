package desktop

import (
	"fmt"
	"os"

	"github.com/pelletier/go-toml/v2"
)

func tomlEntryMatches(entry map[string]any, url string) bool {
	if _, hasCmd := entry["command"]; hasCmd {
		return false
	}
	if _, hasArgs := entry["args"]; hasArgs {
		return false
	}
	if enabled, ok := entry["enabled"].(bool); ok && !enabled {
		return false
	}
	gotURL, ok := entry["url"].(string)
	return ok && gotURL == url
}

func probeTOMLMCP(path, url string) string {
	if info, err := os.Lstat(path); err == nil && info.Mode()&os.ModeSymlink != 0 {
		return "manual"
	} else if err != nil && !os.IsNotExist(err) {
		return "manual"
	}
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return "absent"
		}
		return "manual"
	}
	var doc map[string]any
	if err := toml.Unmarshal(data, &doc); err != nil {
		return "manual"
	}
	rawServers, exists := doc["mcp_servers"]
	if !exists {
		return "none"
	}
	servers, ok := rawServers.(map[string]any)
	if !ok {
		return "manual"
	}
	rawEntry, exists := servers["respire"]
	if !exists {
		return "none"
	}
	entry, ok := rawEntry.(map[string]any)
	if !ok {
		return "manual"
	}
	if tomlEntryMatches(entry, url) {
		return "fresh"
	}
	return "stale"
}

func prepareTOMLInstall(path, url string) ([]byte, bool, error) {
	if info, err := os.Lstat(path); err == nil && info.Mode()&os.ModeSymlink != 0 {
		return nil, false, fmt.Errorf("refusing to modify symlink %s", path)
	} else if err != nil && !os.IsNotExist(err) {
		return nil, false, err
	}
	doc := map[string]any{}
	if data, err := os.ReadFile(path); err != nil {
		if !os.IsNotExist(err) {
			return nil, false, err
		}
	} else if err := toml.Unmarshal(data, &doc); err != nil {
		return nil, false, fmt.Errorf("invalid TOML in %s: %w", path, err)
	}

	var servers map[string]any
	if rawServers, exists := doc["mcp_servers"]; exists {
		var ok bool
		servers, ok = rawServers.(map[string]any)
		if !ok {
			return nil, false, fmt.Errorf("%s field mcp_servers is not a TOML table", path)
		}
	} else {
		servers = map[string]any{}
		doc["mcp_servers"] = servers
	}

	var entry map[string]any
	if rawEntry, exists := servers["respire"]; exists {
		var ok bool
		entry, ok = rawEntry.(map[string]any)
		if !ok {
			return nil, false, fmt.Errorf("%s field mcp_servers.respire is not a TOML table", path)
		}
		if tomlEntryMatches(entry, url) {
			return nil, false, nil
		}
	} else {
		entry = map[string]any{}
		servers["respire"] = entry
	}

	delete(entry, "command")
	delete(entry, "args")
	if enabled, ok := entry["enabled"].(bool); ok && !enabled {
		delete(entry, "enabled")
	}
	entry["url"] = url

	out, err := toml.Marshal(doc)
	if err != nil {
		return nil, false, err
	}
	return out, true, nil
}

func prepareTOMLRemove(path string) ([]byte, bool, error) {
	if info, err := os.Lstat(path); err == nil && info.Mode()&os.ModeSymlink != 0 {
		return nil, false, fmt.Errorf("refusing to modify symlink %s", path)
	} else if err != nil && !os.IsNotExist(err) {
		return nil, false, err
	}
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, false, nil
		}
		return nil, false, err
	}
	var doc map[string]any
	if err := toml.Unmarshal(data, &doc); err != nil {
		return nil, false, fmt.Errorf("invalid TOML in %s: %w", path, err)
	}
	rawServers, exists := doc["mcp_servers"]
	if !exists {
		return nil, false, nil
	}
	servers, ok := rawServers.(map[string]any)
	if !ok {
		return nil, false, fmt.Errorf("%s field mcp_servers is not a TOML table", path)
	}
	rawEntry, exists := servers["respire"]
	if !exists {
		return nil, false, nil
	}
	if _, ok := rawEntry.(map[string]any); !ok {
		return nil, false, fmt.Errorf("%s field mcp_servers.respire is not a TOML table", path)
	}
	delete(servers, "respire")
	if len(servers) == 0 {
		delete(doc, "mcp_servers")
	}
	out, err := toml.Marshal(doc)
	if err != nil {
		return nil, false, err
	}
	return out, true, nil
}
