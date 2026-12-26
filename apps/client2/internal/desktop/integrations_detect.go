package desktop

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

type integrationPaths struct {
	home     string
	env      map[string]string
	lookPath func(string) (string, error)
}

func localIntegrationPaths() (integrationPaths, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return integrationPaths{}, err
	}
	env := map[string]string{}
	for _, key := range []string{"APPDATA", "XDG_CONFIG_HOME", "CODEX_HOME", "KIMI_CODE_HOME", "HERMES_HOME"} {
		env[key] = os.Getenv(key)
	}
	if env["XDG_CONFIG_HOME"] == "" {
		env["XDG_CONFIG_HOME"] = filepath.Join(home, ".config")
	}
	if env["KIMI_CODE_HOME"] == "" {
		env["KIMI_CODE_HOME"] = filepath.Join(home, ".kimi")
	}
	if env["CODEX_HOME"] == "" {
		env["CODEX_HOME"] = filepath.Join(home, ".codex")
	}
	if env["HERMES_HOME"] == "" {
		env["HERMES_HOME"] = filepath.Join(home, ".hermes")
	}
	return integrationPaths{home: home, env: env, lookPath: exec.LookPath}, nil
}

func (p integrationPaths) resolve(path string) string {
	root, rest, _ := strings.Cut(path, "/")
	if root == "~" {
		root = p.home
	} else if strings.HasPrefix(root, "$") {
		root = p.env[root[1:]]
	}
	if root == "" {
		return ""
	}
	return filepath.Join(root, filepath.FromSlash(rest))
}

func detectIntegrations(paths integrationPaths) map[string]any {
	targets := []integrationTargetView{}
	var unreadable []string
	for _, spec := range integrationCatalog {
		target := detectIntegration(paths, spec)
		if target.Detected {
			targets = append(targets, target)
		} else if target.Error != "" {
			unreadable = append(unreadable, target.Name+": "+target.Error)
		}
	}
	state := map[string]any{"targets": targets, "genericPrompt": genericMCPPrompt}
	if len(unreadable) > 0 {
		state["error"] = strings.Join(unreadable, "; ")
	}
	return state
}

func detectIntegration(paths integrationPaths, spec integrationSpec) integrationTargetView {
	target := integrationTargetView{ID: spec.id, Name: spec.name, Capability: "mcp", Prompt: integrationPrompt(spec)}
	if spec.repo != "" {
		target.Capability = "plugin"
	}
	report := func(err error) {
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			target.Error = "Unable to read local integration: " + err.Error()
		}
	}
	exists := func(path string) bool {
		if path == "" {
			return false
		}
		_, err := os.Stat(path)
		report(err)
		return err == nil
	}
	for _, binary := range spec.binaries {
		if paths.lookPath != nil {
			if found, err := paths.lookPath(binary); err == nil && found != "" {
				target.Detected = true
			}
		}
	}
	for _, root := range spec.roots {
		if exists(paths.resolve(root)) {
			target.Detected = true
		}
	}
	for _, pattern := range spec.installs {
		path := paths.resolve(pattern)
		if exists(path) {
			if spec.id == "codex" {
				valid, err := codexPluginPayload(path)
				report(err)
				if !valid {
					continue
				}
			}
			target.Installed, target.Detected, target.Detail = true, true, path
		}
	}
	if spec.repo != "" {
		for _, root := range spec.roots {
			base := paths.resolve(root)
			if base == "" {
				continue
			}
			names := spec.packages
			// Codex preferences under <home>/respire are not plugin payloads.
			if spec.id == "codex" {
				names = []string{"respire", "respire-codex"}
			}
			for _, name := range names {
				for _, prefix := range []string{"", "plugins", "extensions", "node_modules", "agent/node_modules", "agent/npm/node_modules", "npm/node_modules", "agent/git", "plugins/node_modules"} {
					if spec.id == "codex" && prefix == "" {
						continue
					}
					if path := filepath.Join(base, filepath.FromSlash(prefix), filepath.FromSlash(name)); exists(path) {
						if spec.id == "workbuddy" {
							valid, err := workBuddyPayload(path, name)
							report(err)
							if !valid {
								continue
							}
						}
						if spec.id == "codex" {
							valid, err := codexPluginPayload(path)
							report(err)
							if !valid {
								continue
							}
						}
						target.Installed, target.Detected, target.Detail = true, true, path
					}
				}
				if spec.id == "codex" {
					matches, err := filepath.Glob(filepath.Join(base, "plugins", "cache", "*", name, "*"))
					report(err)
					for _, path := range matches {
						valid, err := codexPluginPayload(path)
						report(err)
						if valid {
							target.Installed, target.Detected, target.Detail = true, true, path
						}
					}
				}
			}
			if spec.id == "workbuddy" {
				path, err := workBuddyInstallation(base)
				report(err)
				if path != "" {
					target.Installed, target.Detected, target.Detail = true, true, path
				}
			}
		}
	} else {
		for _, config := range spec.configs {
			path := paths.resolve(config)
			if path == "" {
				continue
			}
			data, err := os.ReadFile(path)
			if errors.Is(err, os.ErrNotExist) {
				continue
			}
			report(err)
			if err != nil {
				continue
			}
			target.Detected = true
			value, err := integrationJSON(data)
			report(err)
			if err == nil && hasRespireMCP(value) {
				target.Installed, target.Detail = true, path
			}
		}
	}
	return target
}

func pluginPayload(root, manifest, name string, files ...string) (bool, error) {
	data, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(manifest)))
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	value, err := integrationJSON(data)
	if err != nil {
		return false, err
	}
	object, _ := value.(map[string]any)
	if object["name"] != name {
		return false, nil
	}
	for _, file := range files {
		info, err := os.Stat(filepath.Join(root, filepath.FromSlash(file)))
		if errors.Is(err, os.ErrNotExist) {
			return false, nil
		}
		if err != nil {
			return false, err
		}
		if !info.Mode().IsRegular() {
			return false, nil
		}
	}
	return true, nil
}

func codexPluginPayload(root string) (bool, error) {
	return pluginPayload(root, ".codex-plugin/plugin.json", "respire", "hooks/hooks.json", "lib/hook.js")
}

func workBuddyPayload(root, name string) (bool, error) {
	if name == "respire-connector" {
		return pluginPayload(root, ".codebuddy-plugin/plugin.json", name, "mcp.json", "hooks/connector_auth.py", "hooks/respire_runtime.py")
	}
	info, err := os.Stat(filepath.Join(root, "hooks", "respire.py"))
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return info.Mode().IsRegular(), nil
}

func workBuddyInstallation(base string) (string, error) {
	data, err := os.ReadFile(filepath.Join(base, "plugins", "installed_plugins.json"))
	if errors.Is(err, os.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", err
	}
	var registry struct {
		Plugins map[string][]struct {
			InstallPath string `json:"installPath"`
		} `json:"plugins"`
	}
	if err := json.Unmarshal(data, &registry); err != nil {
		return "", err
	}
	for key, entries := range registry.Plugins {
		name, _, _ := strings.Cut(key, "@")
		if name != "respire" && name != "respire-connector" {
			continue
		}
		for _, entry := range entries {
			path := entry.InstallPath
			if !filepath.IsAbs(path) {
				continue
			}
			relative, err := filepath.Rel(base, path)
			if err != nil || relative == ".." || strings.HasPrefix(relative, ".."+string(filepath.Separator)) {
				continue
			}
			valid, err := workBuddyPayload(path, name)
			if err != nil {
				return "", err
			}
			if valid {
				return path, nil
			}
		}
	}
	return "", nil
}

func hasRespireMCP(value any) bool {
	object, ok := value.(map[string]any)
	if !ok {
		return false
	}
	for _, key := range []string{"mcpServers", "servers", "mcp", "context_servers"} {
		servers, _ := object[key].(map[string]any)
		if entry, ok := servers["respire"].(map[string]any); ok && len(entry) > 0 && entry["disabled"] != true && entry["enabled"] != false {
			// A named entry must contain a real transport, including Zed's nested command.
			for _, transport := range []string{"command", "url", "httpUrl", "serverUrl"} {
				switch v := entry[transport].(type) {
				case string:
					if strings.TrimSpace(v) != "" {
						return true
					}
				case []any:
					if len(v) > 0 {
						return true
					}
				case map[string]any:
					if path, _ := v["path"].(string); path != "" {
						return true
					}
				}
			}
		}
	}
	if nested, ok := object["mcp"].(map[string]any); ok {
		return hasRespireMCP(nested)
	}
	return false
}

// JSONC is used by VS Code, Zed and OpenCode. Preserve strings while stripping
// comments and trailing commas; malformed input remains an explicit error.
func integrationJSON(data []byte) (any, error) {
	data = bytes.TrimPrefix(data, []byte{0xef, 0xbb, 0xbf})
	clean := append([]byte(nil), data...)
	quoted, escaped := false, false
	for i := 0; i < len(clean); i++ {
		c := clean[i]
		if quoted {
			if escaped {
				escaped = false
			} else if c == 0x5c {
				escaped = true
			} else if c == '"' {
				quoted = false
			}
			continue
		}
		if c == '"' {
			quoted = true
			continue
		}
		if c != '/' || i+1 >= len(clean) {
			continue
		}
		if clean[i+1] == '/' {
			for i < len(clean) && clean[i] != '\n' {
				clean[i] = ' '
				i++
			}
		} else if clean[i+1] == '*' {
			clean[i], clean[i+1] = ' ', ' '
			i += 2
			for i+1 < len(clean) && !(clean[i] == '*' && clean[i+1] == '/') {
				clean[i] = ' '
				i++
			}
			if i+1 >= len(clean) {
				return nil, fmt.Errorf("unterminated JSON comment")
			}
			clean[i], clean[i+1] = ' ', ' '
			i++
		}
	}
	quoted, escaped = false, false
	for i, c := range clean {
		if quoted {
			if escaped {
				escaped = false
			} else if c == 0x5c {
				escaped = true
			} else if c == '"' {
				quoted = false
			}
			continue
		}
		if c == '"' {
			quoted = true
			continue
		}
		if c == ',' {
			j := i + 1
			for j < len(clean) && strings.ContainsRune(" \t\r\n", rune(clean[j])) {
				j++
			}
			if j < len(clean) && (clean[j] == '}' || clean[j] == ']') {
				clean[i] = ' '
			}
		}
	}
	var value any
	err := json.Unmarshal(clean, &value)
	return value, err
}
