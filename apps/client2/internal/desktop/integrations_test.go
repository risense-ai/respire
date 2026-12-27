package desktop

import (
	"bytes"
	"context"
	"encoding/json"
	"io/fs"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"unicode"
)

func TestIntegrationCatalogIconsExist(t *testing.T) {
	data, err := os.ReadFile("frontend/icons.js")
	if err != nil {
		t.Fatal(err)
	}
	// Parse the literal img/svg entries in the exported hostIcons object.
	object := strings.SplitN(string(data), "export const hostIcons = {", 2)
	if len(object) != 2 {
		t.Fatal("hostIcons export missing")
	}
	entries := regexp.MustCompile("(?m)^  (?:\"([^\"]+)\"|([a-z][a-z0-9-]*)): \\{\\s*(img|svg):\\s*(\"[^\"]+\"|`[^`]+`),?\\s*\\},")
	icons := map[string]bool{}
	for _, entry := range entries.FindAllStringSubmatch(object[1], -1) {
		id := entry[1] + entry[2]
		if icons[id] {
			t.Fatalf("duplicate icon: %s", id)
		}
		icons[id] = true
		if entry[3] != "img" {
			continue
		}
		var source string
		if err := json.Unmarshal([]byte(entry[4]), &source); err != nil {
			t.Fatal(err)
		}
		if !filepath.IsLocal(source) {
			t.Fatalf("icon must be local to frontend: %s", source)
		}
		info, err := os.Stat(filepath.Join("frontend", filepath.FromSlash(source)))
		if err != nil {
			t.Fatalf("%s: %v", id, err)
		}
		if !info.Mode().IsRegular() || info.Size() <= 0 || info.Size() > 65536 {
			t.Fatalf("%s: icon must be a nonempty file <= 64 KiB (size %d)", id, info.Size())
		}
	}
	for _, spec := range integrationCatalog {
		if !icons[spec.id] {
			t.Errorf("missing img/svg hostIcons entry for %s", spec.id)
		}
	}
}

func integrationTestPaths(t *testing.T) integrationPaths {
	t.Helper()
	home := t.TempDir()
	return integrationPaths{home: home, env: map[string]string{
		"CODEX_HOME": filepath.Join(home, ".codex"), "APPDATA": filepath.Join(home, "roaming"), "XDG_CONFIG_HOME": filepath.Join(home, "config"),
		"KIMI_CODE_HOME": filepath.Join(home, "custom-kimi"), "HERMES_HOME": filepath.Join(home, "custom-hermes"),
	}, lookPath: func(string) (string, error) { return "", os.ErrNotExist }}
}

func integrationFixture(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0600); err != nil {
		t.Fatal(err)
	}
}

func integrationSpecByID(t *testing.T, id string) integrationSpec {
	t.Helper()
	for _, spec := range integrationCatalog {
		if spec.id == id {
			return spec
		}
	}
	t.Fatalf("unknown target %s", id)
	return integrationSpec{}
}

func TestIntegrationsCatalogAndBinaryDetection(t *testing.T) {
	paths := integrationTestPaths(t)
	if len(integrationCatalog) != 19 {
		t.Fatalf("catalog count = %d", len(integrationCatalog))
	}
	if got := detectIntegrations(paths)["targets"].([]integrationTargetView); len(got) != 0 {
		t.Fatalf("empty home: %+v", got)
	}
	seen := map[string]bool{}
	for _, spec := range integrationCatalog {
		if seen[spec.id] {
			t.Fatalf("duplicate %s", spec.id)
		}
		seen[spec.id] = true
		t.Run(spec.id, func(t *testing.T) {
			p := paths
			p.lookPath = func(binary string) (string, error) {
				if binary == spec.binaries[0] {
					return filepath.Join(paths.home, binary), nil
				}
				return "", os.ErrNotExist
			}
			target := detectIntegration(p, spec)
			if !target.Detected || target.Installed || target.Error != "" {
				t.Fatalf("binary: %+v", target)
			}
			if len(target.Prompt) > 350 || !strings.Contains(target.Prompt, spec.name) {
				t.Fatalf("prompt: %s", target.Prompt)
			}
			for _, r := range target.Prompt {
				if unicode.Is(unicode.Han, r) {
					t.Fatal("prompt must be English")
				}
			}
		})
	}
}

func TestOfficialPluginInstallDetection(t *testing.T) {
	cases := []struct{ id, path string }{
		{"antigravity", "~/.gemini/config/plugins/respire-antigravity/package.json"},
		{"omp", "~/.omp/node_modules/@rsrsai/omp/package.json"},
		{"omp", "~/.omp/plugins/respire-omp/package.json"},
		{"codex", "~/.codex/plugins/respire/plugin.json"},
		{"codex", "~/.codex/plugins/cache/official/respire/1.0/plugin.json"},
		{"dsh", "~/.dsh/node_modules/@rsrsai/dsh/package.json"},
		{"dsh", "$APPDATA/dsh/plugins/respire-memory/package.json"},
		{"pi", "~/.pi/agent/node_modules/@rsrsai/pi/package.json"},
		{"magpie", "~/.magpie/node_modules/@rsrsai/magpie/package.json"},
		{"magpie", "~/.magpie/plugins/respire-magpie/package.json"},
		{"qoder", "~/.qoder/plugins/respire-qoder/package.json"},
		{"kimi-code", "$KIMI_CODE_HOME/plugins/managed/respire/plugin.json"},
		{"dimcode", "~/.dimcode/v2/plugins/respire/plugin.json"},
		{"dimcode", "~/.dim/v2/plugins/respire/plugin.json"},
		{"hermes", "$HERMES_HOME/plugins/respire/plugin.yaml"},
		{"workbuddy", "~/.workbuddy/plugins/respire/plugin.json"},
		{"workbuddy", "~/.codebuddy/plugins/respire-connector/plugin.json"},
		{"zcode", "~/.zcode/plugins/respire/plugin.json"},
		{"zcode", "~/.zcode/plugins/risense-zcode/plugin.json"},
	}
	for _, tc := range cases {
		t.Run(tc.id+tc.path, func(t *testing.T) {
			paths := integrationTestPaths(t)
			spec := integrationSpecByID(t, tc.id)
			integrationFixture(t, paths.resolve(tc.path), `{}`)
			if tc.id == "codex" {
				codexInstallFixture(t, filepath.Dir(paths.resolve(tc.path)))
			}
			if tc.id == "workbuddy" {
				root := filepath.Dir(paths.resolve(tc.path))
				workBuddyInstallFixture(t, root, filepath.Base(root))
			}
			before := snapshotIntegrationFiles(t, paths.home)
			target := detectIntegration(paths, spec)
			if !target.Detected || !target.Installed || target.Detail == "" {
				t.Fatalf("installation: %+v", target)
			}
			after := snapshotIntegrationFiles(t, paths.home)
			if !bytes.Equal(before, after) {
				t.Fatal("detection modified files")
			}
		})
	}
}

func TestPluginDeclarationsDoNotProveInstallation(t *testing.T) {
	for _, id := range []string{"omp", "dsh", "pi", "magpie"} {
		t.Run(id, func(t *testing.T) {
			paths := integrationTestPaths(t)
			spec := integrationSpecByID(t, id)
			path := filepath.Join(paths.resolve(spec.roots[0]), "settings.json")
			integrationFixture(t, path, `{"packages":["npm:@rsrsai/`+id+`@1.0.0"]}`)
			if target := detectIntegration(paths, spec); target.Installed {
				t.Fatalf("package: %+v", target)
			}
			integrationFixture(t, path, `{"description":"@rsrsai/`+id+`"}`)
			if target := detectIntegration(paths, spec); target.Installed {
				t.Fatalf("false positive: %+v", target)
			}
		})
	}
}

func TestMCPClientsReadRealConfigurations(t *testing.T) {
	for _, id := range []string{"claude-code", "claude-desktop", "cursor", "windsurf", "vscode", "opencode", "zed"} {
		spec := integrationSpecByID(t, id)
		for _, config := range spec.configs {
			t.Run(id+config, func(t *testing.T) {
				paths := integrationTestPaths(t)
				path := paths.resolve(config)
				content := `{"mcpServers":{"respire":{"command":"rsrs","args":["mcp"]}}}`
				if id == "vscode" {
					content = `{"servers":{"respire":{"command":"rsrs","args":["mcp"]}}}`
				}
				if id == "opencode" {
					content = `{"mcp":{"respire":{"type":"local","command":["rsrs","mcp"]}}}`
				}
				if id == "zed" {
					content = `{"context_servers":{"respire":{"command":{"path":"rsrs","args":["mcp"]}}}}`
				}
				integrationFixture(t, path, content)
				target := detectIntegration(paths, spec)
				if !target.Detected || !target.Installed || target.Error != "" {
					t.Fatalf("MCP: %+v", target)
				}
				got, err := os.ReadFile(path)
				if err != nil || string(got) != content {
					t.Fatal("config changed")
				}
				integrationFixture(t, path, `{"description":"respire","mcpServers":{"other":{"command":"rsrs"}}}`)
				if detectIntegration(paths, spec).Installed {
					t.Fatal("unrelated entry marked installed")
				}
				integrationFixture(t, path, `{"mcpServers":`)
				target = detectIntegration(paths, spec)
				if target.Installed || target.Error == "" {
					t.Fatalf("malformed config hidden: %+v", target)
				}
			})
		}
	}
}

func TestMCPJSONCAndDisabledEntries(t *testing.T) {
	cases := []struct {
		input     string
		installed bool
		invalid   bool
	}{
		{`{// respire is only a comment
"servers":{"other":{"command":"other"}}}`, false, false},
		{`{/* comment */"mcp":{"servers":{"respire":{"url":"http://localhost/mcp",},},},}`, true, false},
		{`{"mcpServers":{"respire":{"command":"rsrs","disabled":true}}}`, false, false},
		{`{"mcp":{"respire":{"command":["rsrs","mcp"],"enabled":false}}}`, false, false},
		{`{"mcpServers":{"respire":{}}}`, false, false},
		{`{/* unfinished`, false, true},
		{`{} trailing`, false, true},
	}
	for _, tc := range cases {
		value, err := integrationJSON([]byte(tc.input))
		if (err != nil) != tc.invalid {
			t.Fatalf("parse %s: %v", tc.input, err)
		}
		if err == nil && hasRespireMCP(value) != tc.installed {
			t.Fatalf("MCP mismatch: %s", tc.input)
		}
	}
	bom := append([]byte{0xef, 0xbb, 0xbf}, []byte(`{"servers":{"respire":{"command":"rsrs"}}}`)...)
	value, err := integrationJSON(bom)
	if err != nil || !hasRespireMCP(value) {
		t.Fatalf("BOM config: %v", err)
	}
}

func TestHostPreferencesAreNotPluginInstallations(t *testing.T) {
	paths := integrationTestPaths(t)
	integrationFixture(t, filepath.Join(paths.home, ".codex", "respire", "settings.json"), `{}`)
	if got := detectIntegration(paths, integrationSpecByID(t, "codex")); !got.Detected || got.Installed {
		t.Fatalf("Codex preferences: %+v", got)
	}
	integrationFixture(t, filepath.Join(paths.home, ".gemini", "settings.json"), `{}`)
	if got := detectIntegration(paths, integrationSpecByID(t, "antigravity")); got.Detected {
		t.Fatalf("Gemini is not Antigravity: %+v", got)
	}
	paths.env["CODEX_HOME"] = filepath.Join(paths.home, "custom-codex")
	integrationFixture(t, filepath.Join(paths.home, ".codex", "plugins", "respire", "plugin.json"), `{}`)
	if got := detectIntegration(paths, integrationSpecByID(t, "codex")); got.Detected || got.Installed {
		t.Fatalf("default profile leaked: %+v", got)
	}
	codexInstallFixture(t, filepath.Join(paths.env["CODEX_HOME"], "plugins", "respire"))
	if got := detectIntegration(paths, integrationSpecByID(t, "codex")); !got.Installed {
		t.Fatalf("custom profile missed: %+v", got)
	}
}

func codexInstallFixture(t *testing.T, root string) {
	t.Helper()
	integrationFixture(t, filepath.Join(root, ".codex-plugin", "plugin.json"), `{"name":"respire","hooks":"./hooks/hooks.json"}`)
	integrationFixture(t, filepath.Join(root, "hooks", "hooks.json"), `{"hooks":{}}`)
	integrationFixture(t, filepath.Join(root, "lib", "hook.js"), "// Synthetic plugin payload")
}

func workBuddyInstallFixture(t *testing.T, root, name string) {
	t.Helper()
	if name == "respire" {
		integrationFixture(t, filepath.Join(root, "hooks", "respire.py"), "# Synthetic hook")
		return
	}
	integrationFixture(t, filepath.Join(root, ".codebuddy-plugin", "plugin.json"), `{"name":"respire-connector"}`)
	for _, file := range []string{"mcp.json", "hooks/connector_auth.py", "hooks/respire_runtime.py"} {
		integrationFixture(t, filepath.Join(root, filepath.FromSlash(file)), "{}")
	}
}

func TestEmptyPluginDirectoriesDoNotProveInstallation(t *testing.T) {
	for _, tc := range []struct{ id, path string }{
		{"workbuddy", "~/.workbuddy/plugins/respire"}, {"workbuddy", "~/.workbuddy/respire"},
		{"workbuddy", "~/.codebuddy/respire-connector"}, {"codex", "~/.codex/hooks/respire.json"},
		{"codex", "~/.codex/plugins/cache/rsrsai/respire/local"},
	} {
		t.Run(tc.path, func(t *testing.T) {
			paths := integrationTestPaths(t)
			if err := os.MkdirAll(paths.resolve(tc.path), 0700); err != nil {
				t.Fatal(err)
			}
			if got := detectIntegration(paths, integrationSpecByID(t, tc.id)); got.Installed {
				t.Fatalf("empty path accepted: %+v", got)
			}
		})
	}
}

func TestWorkBuddyInstalledPluginRegistry(t *testing.T) {
	for _, root := range []string{"~/.workbuddy", "~/.codebuddy"} {
		for _, name := range []string{"respire", "respire-connector"} {
			t.Run(root+name, func(t *testing.T) {
				paths := integrationTestPaths(t)
				base := paths.resolve(root)
				installPath := filepath.Join(base, "plugins", "cache", "risense-workbuddy", name, "1.0.0")
				registry := map[string]any{"version": 2, "plugins": map[string]any{name + "@risense-workbuddy": []any{map[string]any{"installPath": installPath}}}}
				data, err := json.Marshal(registry)
				if err != nil {
					t.Fatal(err)
				}
				integrationFixture(t, filepath.Join(base, "plugins", "installed_plugins.json"), string(data))
				spec := integrationSpecByID(t, "workbuddy")
				if target := detectIntegration(paths, spec); target.Installed {
					t.Fatalf("missing payload accepted: %+v", target)
				}
				workBuddyInstallFixture(t, installPath, name)
				before := snapshotIntegrationFiles(t, paths.home)
				if target := detectIntegration(paths, spec); !target.Installed || target.Detail != installPath {
					t.Fatalf("registered payload missed: %+v", target)
				}
				if !bytes.Equal(before, snapshotIntegrationFiles(t, paths.home)) {
					t.Fatal("registry mutated")
				}
			})
		}
	}
}

func snapshotIntegrationFiles(t *testing.T, root string) []byte {
	t.Helper()
	files := map[string]string{}
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return nil
		}
		content, err := os.ReadFile(path)
		files[path] = string(content)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	data, err := json.Marshal(files)
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func TestIntegrationsReadErrorsAndRoutes(t *testing.T) {
	paths := integrationTestPaths(t)
	spec := integrationSpecByID(t, "cursor")
	if err := os.MkdirAll(paths.resolve(spec.configs[0]), 0700); err != nil {
		t.Fatal(err)
	}
	target := detectIntegration(paths, spec)
	if target.Error == "" || target.Installed {
		t.Fatalf("unreadable config: %+v", target)
	}
	d := &desktop{}
	for _, path := range []string{"integrations-toggle", "integrations-cleanup-legacy", "integrations-clear-grants"} {
		if d.integrationsRoute(httptest.NewRecorder(), httptest.NewRequest(http.MethodPost, "/api/"+path, nil)) {
			t.Fatal("mutation route still active")
		}
	}
	rec := httptest.NewRecorder()
	d.integrationsRoute(rec, httptest.NewRequest(http.MethodPost, "/api/integrations-state", nil))
	if rec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("status %d", rec.Code)
	}
	// Inject only temporary user paths for the production HTTP entry point.
	t.Setenv("HOME", paths.home)
	t.Setenv("USERPROFILE", paths.home)
	for key, value := range paths.env {
		t.Setenv(key, value)
	}
	t.Setenv("PATH", t.TempDir())
	rec = httptest.NewRecorder()
	if !d.integrationsRoute(rec, httptest.NewRequest(http.MethodGet, "/api/integrations-state", nil)) || rec.Code != 200 {
		t.Fatal("read route failed")
	}
	var response struct {
		OK     bool `json:"ok"`
		Result struct {
			GenericPrompt string `json:"genericPrompt"`
		} `json:"result"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &response); err != nil {
		t.Fatal(err)
	}
	if !response.OK || response.Result.GenericPrompt != genericMCPPrompt {
		t.Fatalf("unexpected response: %+v", response)
	}
	if result := d.buildIntegrationsState(context.Background()); result["genericPrompt"] != genericMCPPrompt {
		t.Fatal("generic mismatch")
	}
}

func TestIntegrationsStateMCPURLs(t *testing.T) {
	d := newTelemetryDesktop(t)
	paths := integrationTestPaths(t)
	t.Setenv("HOME", paths.home)
	t.Setenv("USERPROFILE", paths.home)
	for key, value := range paths.env {
		t.Setenv(key, value)
	}
	t.Setenv("PATH", t.TempDir())
	for _, tc := range []struct{ name, endpoint, port string }{
		{"custom", "http://127.0.0.1:17969", "17969"},
		{"missing-port", "http://127.0.0.1", "15169"},
		{"empty", "", "15169"},
		{"nil-manager", "", "15169"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			candidate := &desktop{m: d.m}
			if tc.name == "nil-manager" {
				candidate.m = nil
			} else {
				candidate.m.Endpoint = tc.endpoint
			}
			rec := httptest.NewRecorder()
			if !candidate.integrationsRoute(rec, httptest.NewRequest(http.MethodGet, "/api/integrations-state", nil)) || rec.Code != http.StatusOK {
				t.Fatalf("integrations route: %d %s", rec.Code, rec.Body)
			}
			var response struct {
				OK     bool `json:"ok"`
				Result struct {
					MCP map[string]string `json:"mcp"`
				} `json:"result"`
			}
			if err := json.Unmarshal(rec.Body.Bytes(), &response); err != nil || !response.OK {
				t.Fatalf("integrations response: %s / %v", rec.Body, err)
			}
			mcp := response.Result.MCP
			if want := "http://127.0.0.1:" + tc.port + "/mcp"; mcp["localUrl"] != want {
				t.Fatalf("local URL = %q, want %q", mcp["localUrl"], want)
			}
			if tc.name == "custom" && mcp["localUrl"] != candidate.m.Endpoint+"/mcp" {
				t.Fatalf("local URL does not match endpoint: %v", mcp)
			}
			// The placeholder is deliberately not a valid URL hostname.
			lan, err := url.Parse(strings.ReplaceAll(mcp["lanUrl"], "<LAN_IP>", "192.0.2.1"))
			if err != nil || lan.Scheme != "http" || lan.Port() != tc.port || lan.Path != "/mcp" || lan.RawQuery != "" || lan.Fragment != "" {
				t.Fatalf("LAN URL = %q / %v", mcp["lanUrl"], err)
			}
			ip := net.ParseIP(lan.Hostname())
			if ip == nil || ip.To4() == nil || !ip.IsGlobalUnicast() || ip.IsLoopback() || ip.IsLinkLocalUnicast() {
				t.Fatalf("LAN hostname = %q", lan.Hostname())
			}
		})
	}
}
