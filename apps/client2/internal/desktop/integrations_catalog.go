package desktop

type integrationSpec struct {
	id, name, repo                     string
	binaries, roots, installs, configs []string
	packages                           []string
}

// Paths use explicit roots so detection never needs to run a host or installer.
var integrationCatalog = []integrationSpec{
	{id: "antigravity", name: "Antigravity", repo: "respire-antigravity", binaries: []string{"antigravity"}, roots: []string{"~/.gemini/antigravity", "$APPDATA/Antigravity", "$XDG_CONFIG_HOME/Antigravity", "~/Library/Application Support/Antigravity"}, installs: []string{"~/.gemini/config/plugins/respire-antigravity"}},
	{id: "omp", name: "Oh My Pi", repo: "respire-omp", binaries: []string{"omp"}, roots: []string{"~/.omp"}, installs: []string{"~/.omp/plugins/respire-omp", "~/.omp/respire-omp"}, packages: []string{"@rsrsai/omp", "respire-omp"}},
	{id: "codex", name: "Codex", repo: "respire-codex", binaries: []string{"codex"}, roots: []string{"$CODEX_HOME"}, installs: []string{"$CODEX_HOME/plugins/respire", "$CODEX_HOME/plugins/respire-codex", "$CODEX_HOME/hooks/respire", "$CODEX_HOME/hooks/respire-codex"}},
	{id: "dsh", name: "DeepSeek Shell", repo: "respire-dsh", binaries: []string{"dsh"}, roots: []string{"~/.dsh", "~/.deepseek", "$APPDATA/dsh"}, packages: []string{"@rsrsai/dsh", "respire-memory"}},
	{id: "pi", name: "Pi", repo: "respire-pi", binaries: []string{"pi"}, roots: []string{"~/.pi"}, packages: []string{"@rsrsai/pi"}},
	{id: "magpie", name: "Magpie", repo: "respire-magpie", binaries: []string{"magpie"}, roots: []string{"~/.magpie"}, packages: []string{"@rsrsai/magpie", "respire-magpie"}},
	{id: "qoder", name: "Qoder", repo: "respire-qoder", binaries: []string{"qoder", "qodercli"}, roots: []string{"~/.qoder"}, installs: []string{"~/.qoder/plugins/respire-qoder"}},
	{id: "kimi-code", name: "Kimi Code", repo: "respire-kimi", binaries: []string{"kimi"}, roots: []string{"$KIMI_CODE_HOME"}, installs: []string{"$KIMI_CODE_HOME/plugins/managed/respire"}},
	{id: "dimcode", name: "DimCode", repo: "respire-dimcode", binaries: []string{"dimcode", "dim"}, roots: []string{"~/.dimcode", "~/.dim"}, installs: []string{"~/.dimcode/v2/plugins/respire", "~/.dim/v2/plugins/respire"}},
	{id: "hermes", name: "Hermes", repo: "respire-hermes", binaries: []string{"hermes"}, roots: []string{"$HERMES_HOME"}, installs: []string{"$HERMES_HOME/plugins/respire/plugin.yaml"}},
	{id: "workbuddy", name: "WorkBuddy", repo: "respire-workbuddy", binaries: []string{"workbuddy", "codebuddy"}, roots: []string{"~/.workbuddy", "~/.codebuddy"}, packages: []string{"respire", "respire-connector"}},
	{id: "zcode", name: "ZCode", repo: "respire-zcode", binaries: []string{"zcode"}, roots: []string{"~/.zcode", "~/.zigcode"}, installs: []string{"~/.zcode/plugins/respire", "~/.zcode/plugins/risense-zcode"}},
	{id: "claude-code", name: "Claude Code", binaries: []string{"claude"}, roots: []string{"~/.claude"}, configs: []string{"~/.claude.json", "~/.claude/settings.json"}},
	{id: "claude-desktop", name: "Claude Desktop", binaries: []string{"claude-desktop"}, configs: []string{"$APPDATA/Claude/claude_desktop_config.json", "~/Library/Application Support/Claude/claude_desktop_config.json", "$XDG_CONFIG_HOME/Claude/claude_desktop_config.json"}, roots: []string{"$APPDATA/Claude", "~/Library/Application Support/Claude", "$XDG_CONFIG_HOME/Claude"}},
	{id: "cursor", name: "Cursor", binaries: []string{"cursor"}, roots: []string{"~/.cursor"}, configs: []string{"~/.cursor/mcp.json"}},
	{id: "windsurf", name: "Windsurf", binaries: []string{"windsurf"}, roots: []string{"~/.codeium/windsurf"}, configs: []string{"~/.codeium/windsurf/mcp_config.json"}},
	{id: "vscode", name: "VS Code", binaries: []string{"code", "code-insiders"}, roots: []string{"~/.vscode"}, configs: []string{"$APPDATA/Code/User/mcp.json", "$APPDATA/Code/User/settings.json", "$XDG_CONFIG_HOME/Code/User/mcp.json", "$XDG_CONFIG_HOME/Code/User/settings.json", "~/Library/Application Support/Code/User/mcp.json", "~/Library/Application Support/Code/User/settings.json"}},
	{id: "opencode", name: "OpenCode", binaries: []string{"opencode"}, roots: []string{"$XDG_CONFIG_HOME/opencode"}, configs: []string{"$XDG_CONFIG_HOME/opencode/opencode.json", "$XDG_CONFIG_HOME/opencode/opencode.jsonc", "~/.opencode.json"}},
	{id: "zed", name: "Zed", binaries: []string{"zed"}, roots: []string{"$XDG_CONFIG_HOME/zed"}, configs: []string{"$XDG_CONFIG_HOME/zed/settings.json", "$APPDATA/Zed/settings.json"}},
}

func integrationPrompt(spec integrationSpec) string {
	if spec.repo == "" {
		return "Set up Respire in " + spec.name + ". " + genericMCPPrompt
	}
	source := "https://github.com/risense-ai/" + spec.repo
	switch spec.id {
	case "omp", "dsh", "pi", "magpie":
		source = "https://www.npmjs.com/package/@rsrsai/" + spec.id
	case "kimi-code":
		source = "https://github.com/risense-ai/respire-kimi"
	}
	return "Install the official Respire plugin for " + spec.name + " from " + source + " following its README. Preserve existing settings and verify it works."
}
