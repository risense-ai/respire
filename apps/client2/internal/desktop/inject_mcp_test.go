package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"respire-client2/internal/host"
	"strings"
	"testing"

	"github.com/pelletier/go-toml/v2"
)

func TestMCPJSONInstallMergeProbeAndRemove(t *testing.T) {
	e := testHome(t)
	e.mcpURL = "http://127.0.0.1:15999/mcp"

	if got := probeMCP(e, "claude"); got == nil || got.State != "absent" || got.Transport != "http" {
		t.Fatalf("absent probe = %+v", got)
	}

	claudePath := filepath.Join(e.home, ".claude.json")
	seed := `{"userId":9007199254740993,"mcpServers":{"other":{"type":"stdio","command":"npx"},"respire":{"command":"rsrs","args":["mcp"],"timeout":30}}}`
	if err := os.WriteFile(claudePath, []byte(seed), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "stale" {
		t.Fatalf("legacy command probe = %+v", got)
	}

	changed, err := installMCP(e, "claude")
	if err != nil || !changed {
		t.Fatalf("installMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "fresh" {
		t.Fatalf("fresh probe = %+v", got)
	}

	// Idempotent second install
	changed, err = installMCP(e, "claude")
	if err != nil || changed {
		t.Fatalf("second installMCP: changed=%v err=%v", changed, err)
	}

	rawAfter := readFile(t, claudePath)
	if !strings.Contains(rawAfter, "9007199254740993") {
		t.Fatalf("large integer precision lost:\n%s", rawAfter)
	}
	cfg := readJSONObject(t, claudePath)
	servers := cfg["mcpServers"].(map[string]any)
	if _, ok := servers["other"]; !ok {
		t.Fatalf("other mcpServer lost: %v", servers)
	}
	respireCfg := servers["respire"].(map[string]any)
	if respireCfg["type"] != "http" || respireCfg["url"] != e.mcpURL {
		t.Fatalf("unexpected respire entry: %v", respireCfg)
	}
	if _, hasCmd := respireCfg["command"]; hasCmd {
		t.Fatalf("legacy command should be removed: %v", respireCfg)
	}
	if respireCfg["timeout"] != json.Number("30") {
		t.Fatalf("custom timeout lost during merge: %v", respireCfg)
	}

	// Stale detection and update
	e.mcpURL = "http://127.0.0.1:15169/mcp"
	if got := probeMCP(e, "claude"); got == nil || got.State != "stale" {
		t.Fatalf("stale probe = %+v", got)
	}
	if changed, err = installMCP(e, "claude"); err != nil || !changed {
		t.Fatalf("stale update: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "fresh" {
		t.Fatalf("updated fresh probe = %+v", got)
	}

	// Legacy enabled=false on generic JSON must be treated as stale and cleared on install
	if err := os.WriteFile(claudePath, []byte(`{"mcpServers":{"respire":{"type":"http","url":"http://127.0.0.1:15169/mcp","enabled":false}}}`), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "stale" {
		t.Fatalf("enabled=false probe = %+v", got)
	}
	if changed, err = installMCP(e, "claude"); err != nil || !changed {
		t.Fatalf("enabled=false installMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "fresh" {
		t.Fatalf("post-clear enabled=false probe = %+v", got)
	}
	if _, hasEnabled := readJSONObject(t, claudePath)["mcpServers"].(map[string]any)["respire"].(map[string]any)["enabled"]; hasEnabled {
		t.Fatalf("enabled=false should be removed on generic JSON")
	}

	// Remove preserves other servers and top-level keys
	if err := os.WriteFile(claudePath, []byte(`{"userId":9007199254740993,"mcpServers":{"other":{"type":"stdio","command":"npx"},"respire":{"type":"http","url":"http://127.0.0.1:15169/mcp"}}}`), 0o644); err != nil {
		t.Fatal(err)
	}
	if changed, err = removeMCP(e, "claude"); err != nil || !changed {
		t.Fatalf("removeMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "none" {
		t.Fatalf("post-remove probe = %+v", got)
	}
	if !strings.Contains(readFile(t, claudePath), "9007199254740993") {
		t.Fatalf("large integer precision lost on remove")
	}
	if changed, err = removeMCP(e, "claude"); err != nil || changed {
		t.Fatalf("second removeMCP: changed=%v err=%v", changed, err)
	}
}

func TestMCPOpencodeInstallRemoveAndAtomicValidation(t *testing.T) {
	e := testHome(t)
	dir := filepath.Join(e.home, ".config", "opencode")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	jsonPath := filepath.Join(dir, "opencode.json")
	if err := os.WriteFile(jsonPath, []byte(`{"instructions":["/tmp/a.md"],"mcp":{"existing":{"type":"local"}}}`), 0o644); err != nil {
		t.Fatal(err)
	}
	if changed, err := installMCP(e, "opencode"); err != nil || !changed {
		t.Fatalf("opencode installMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "opencode"); got == nil || got.State != "fresh" {
		t.Fatalf("opencode probe = %+v", got)
	}
	cfg := readJSONObject(t, jsonPath)
	mcpMap := cfg["mcp"].(map[string]any)
	entry := mcpMap["respire"].(map[string]any)
	if entry["type"] != "remote" || entry["url"] != defaultRuntimeMCPURL || entry["enabled"] != true {
		t.Fatalf("unexpected opencode entry: %v", entry)
	}

	// Malformed opencode.jsonc must abort without modifying opencode.json
	jsoncPath := filepath.Join(dir, "opencode.jsonc")
	if err := os.WriteFile(jsoncPath, []byte(`{broken`), 0o644); err != nil {
		t.Fatal(err)
	}
	beforeRemove := readFile(t, jsonPath)
	if _, err := removeMCP(e, "opencode"); err == nil {
		t.Fatal("expected error when opencode.jsonc is malformed")
	}
	if readFile(t, jsonPath) != beforeRemove {
		t.Fatal("opencode.json was mutated despite malformed opencode.jsonc")
	}
	if err := os.Remove(jsoncPath); err != nil {
		t.Fatal(err)
	}

	if changed, err := removeMCP(e, "opencode"); err != nil || !changed {
		t.Fatalf("opencode removeMCP: changed=%v err=%v", changed, err)
	}
	cfg = readJSONObject(t, jsonPath)
	mcpMap = cfg["mcp"].(map[string]any)
	if _, ok := mcpMap["respire"]; ok {
		t.Fatalf("respire still present: %v", mcpMap)
	}
	if _, ok := mcpMap["existing"]; !ok {
		t.Fatalf("existing opencode mcp lost after remove: %v", mcpMap)
	}
}

func TestMCPCodexTOMLInstallMigrateAndRemove(t *testing.T) {
	e := testHome(t)
	codexDir := filepath.Join(e.home, ".codex")
	if err := os.MkdirAll(codexDir, 0o755); err != nil {
		t.Fatal(err)
	}
	tomlPath := filepath.Join(codexDir, "config.toml")
	initial := strings.Join([]string{
		`model = "gpt-5"`,
		`note = """`,
		"[mcp_servers.respire]",
		`"""`,
		"",
		"[mcp_servers.other]",
		`command = "other-bin"`,
		"",
		"[mcp_servers.respire] # inline comment",
		`command = "rsrs"`,
		`args = [`,
		`  "mcp",`,
		`]`,
		`"u\u0072l" = "http://127.0.0.1:19999/mcp"`,
		`startup_timeout_sec = 30`,
		`enabled = false`,
		"",
		"[mcp_servers.respire.http_headers]",
		`X-Custom = "value"`,
		"",
	}, "\n")
	if err := os.WriteFile(tomlPath, []byte(initial), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "stale" {
		t.Fatalf("legacy/disabled codex probe = %+v", got)
	}
	changed, err := installMCP(e, "codex")
	if err != nil || !changed {
		t.Fatalf("codex installMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "fresh" {
		t.Fatalf("fresh codex probe = %+v", got)
	}
	if changed, err = installMCP(e, "codex"); err != nil || changed {
		t.Fatalf("idempotent codex installMCP: changed=%v err=%v", changed, err)
	}
	var parsed map[string]any
	if err := toml.Unmarshal([]byte(readFile(t, tomlPath)), &parsed); err != nil {
		t.Fatalf("installed codex config.toml is invalid TOML: %v", err)
	}
	if parsed["model"] != "gpt-5" || !strings.Contains(parsed["note"].(string), "[mcp_servers.respire]") {
		t.Fatalf("top-level keys lost: %v", parsed)
	}
	servers := parsed["mcp_servers"].(map[string]any)
	if _, ok := servers["other"]; !ok {
		t.Fatalf("other server lost: %v", servers)
	}
	respire := servers["respire"].(map[string]any)
	if respire["url"] != defaultRuntimeMCPURL || respire["startup_timeout_sec"] != int64(30) {
		t.Fatalf("unexpected respire table: %v", respire)
	}
	if _, hasCmd := respire["command"]; hasCmd {
		t.Fatalf("command should be removed: %v", respire)
	}
	if _, hasArgs := respire["args"]; hasArgs {
		t.Fatalf("args should be removed: %v", respire)
	}
	if _, hasEnabled := respire["enabled"]; hasEnabled {
		t.Fatalf("enabled=false should be removed: %v", respire)
	}
	headers, ok := respire["http_headers"].(map[string]any)
	if !ok || headers["X-Custom"] != "value" {
		t.Fatalf("nested http_headers lost: %v", respire)
	}

	if changed, err = removeMCP(e, "codex"); err != nil || !changed {
		t.Fatalf("codex removeMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "none" {
		t.Fatalf("post-remove codex probe = %+v", got)
	}
	var afterRemove map[string]any
	if err := toml.Unmarshal([]byte(readFile(t, tomlPath)), &afterRemove); err != nil {
		t.Fatalf("post-remove codex config.toml is invalid TOML: %v", err)
	}
	afterServers := afterRemove["mcp_servers"].(map[string]any)
	if _, ok := afterServers["respire"]; ok {
		t.Fatalf("respire (and nested subtable) should be completely removed: %v", afterServers)
	}
	if _, ok := afterServers["other"]; !ok {
		t.Fatalf("other server lost after remove: %v", afterServers)
	}

	// Inline table representation must migrate cleanly without duplicate tables
	inlineTOML := "[mcp_servers]\nrespire = { command = \"rsrs\", args = [\"mcp\"] }\n"
	if err := os.WriteFile(tomlPath, []byte(inlineTOML), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "stale" {
		t.Fatalf("inline table probe = %+v", got)
	}
	if changed, err = installMCP(e, "codex"); err != nil || !changed {
		t.Fatalf("inline table installMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "fresh" {
		t.Fatalf("inline table post-install probe = %+v", got)
	}
	if changed, err = removeMCP(e, "codex"); err != nil || !changed {
		t.Fatalf("inline table removeMCP: changed=%v err=%v", changed, err)
	}
	if got := probeMCP(e, "codex"); got == nil || got.State != "none" {
		t.Fatalf("inline table post-remove probe = %+v", got)
	}
}

func TestMCPRejectsMalformedJSONAndDuplicateTOML(t *testing.T) {
	e := testHome(t)
	badJSON := filepath.Join(e.home, ".workbuddy", "mcp.json")
	if err := os.MkdirAll(filepath.Dir(badJSON), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{
		`{bad json`,
		`{"keep":1} garbage`,
		`{"keep":1} {"unfinished":`,
		`{"mcpServers":{"existing":{"command":"x"}},"mcpServers":{"respire":{"command":"rsrs"}}}`,
		`{"mcpServers":{"respire":{"url":"http://a","u\u0072l":"http://b"}}}`,
		`{"mcpServers":{"respire":"user-managed-value"}}`,
	} {
		if err := os.WriteFile(badJSON, []byte(bad), 0o644); err != nil {
			t.Fatal(err)
		}
		if got := probeMCP(e, "workbuddy"); got == nil || got.State != "manual" {
			t.Fatalf("malformed/duplicate/non-object json (%s) probe = %+v", bad, got)
		}
		if _, err := installMCP(e, "workbuddy"); err == nil {
			t.Fatalf("expected error installing into invalid JSON: %s", bad)
		}
		if _, err := removeMCP(e, "workbuddy"); err == nil {
			t.Fatalf("expected error removing from invalid JSON: %s", bad)
		}
		if got := readFile(t, badJSON); got != bad {
			t.Fatalf("invalid JSON was clobbered: %q", got)
		}
	}

	dupTOML := filepath.Join(e.home, ".codex", "config.toml")
	if err := os.MkdirAll(filepath.Dir(dupTOML), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, badTOML := range []string{
		"[mcp_servers.respire] # first\nurl = \"http://a\"\n[mcp_servers.\"respire\"]\nurl = \"http://b\"\n",
		"[mcp_servers]\nrespire = \"user-managed-value\"\n",
	} {
		if err := os.WriteFile(dupTOML, []byte(badTOML), 0o644); err != nil {
			t.Fatal(err)
		}
		if got := probeMCP(e, "codex"); got == nil || got.State != "manual" {
			t.Fatalf("invalid toml (%s) probe = %+v", badTOML, got)
		}
		if _, err := installMCP(e, "codex"); err == nil {
			t.Fatalf("expected error on invalid TOML: %s", badTOML)
		}
		if _, err := removeMCP(e, "codex"); err == nil {
			t.Fatalf("expected error removing invalid TOML: %s", badTOML)
		}
		if got := readFile(t, dupTOML); got != badTOML {
			t.Fatalf("invalid TOML was clobbered: %q", got)
		}
	}

	// commitStagedWrites must roll back newly created files (os.Remove) and existing files when a later write fails
	dir := t.TempDir()
	firstNew := filepath.Join(dir, "first-new.json")
	secondExisting := filepath.Join(dir, "second-existing.json")
	thirdFail := filepath.Join(dir, "third.json")
	if err := os.WriteFile(secondExisting, []byte(`{"orig":true}`), 0o644); err != nil {
		t.Fatal(err)
	}
	origHook := writeAtomicHook
	defer func() { writeAtomicHook = origHook }()
	calls := 0
	writeAtomicHook = func(path string, data []byte, mode os.FileMode) error {
		calls++
		if calls == 3 {
			return errors.New("injected write failure")
		}
		return writeAtomicFile(path, data, mode)
	}
	if _, err := commitStagedWrites([]stagedWrite{
		{path: firstNew, data: []byte(`{"new":true}`)},
		{path: secondExisting, data: []byte(`{"mutated":true}`)},
		{path: thirdFail, data: []byte(`{"fail":true}`)},
	}); err == nil {
		t.Fatal("expected commitStagedWrites to fail on third write")
	}
	if _, err := os.Stat(firstNew); !os.IsNotExist(err) {
		t.Fatalf("newly created first file should be removed on rollback")
	}
	if got := readFile(t, secondExisting); got != `{"orig":true}` {
		t.Fatalf("second existing file not rolled back after third write failed: %q", got)
	}

	// Rollback failure must be joined with the original write error
	calls = 0
	writeAtomicHook = func(path string, data []byte, mode os.FileMode) error {
		calls++
		if calls >= 2 {
			return errors.New("disk full")
		}
		return writeAtomicFile(path, data, mode)
	}
	_, err := commitStagedWrites([]stagedWrite{
		{path: secondExisting, data: []byte(`{"mutated":true}`)},
		{path: thirdFail, data: []byte(`{"new":true}`)},
	})
	if err == nil || !strings.Contains(err.Error(), "disk full") || !strings.Contains(err.Error(), "rollback restore") {
		t.Fatalf("expected joined rollback error, got: %v", err)
	}
	writeAtomicHook = origHook

	// Symlink target must be reported as manual and refused before mutation (both MCP and patchInstructions)
	symlinkTarget := filepath.Join(dir, "real.json")
	if err := os.WriteFile(symlinkTarget, []byte(`{"mcpServers":{}}`), 0o644); err != nil {
		t.Fatal(err)
	}
	claudeLink := filepath.Join(e.home, ".claude.json")
	if symErr := os.Symlink(symlinkTarget, claudeLink); symErr == nil {
		if got := probeMCP(e, "claude"); got == nil || got.State != "manual" {
			t.Fatalf("symlink probe = %+v", got)
		}
		if _, err := installMCP(e, "claude"); err == nil {
			t.Fatal("expected installMCP to refuse symlink target")
		}
		if got := readFile(t, symlinkTarget); got != `{"mcpServers":{}}` {
			t.Fatalf("symlink target modified: %q", got)
		}
	}
	ocTarget := filepath.Join(dir, "real-opencode.json")
	if err := os.WriteFile(ocTarget, []byte(`{"instructions":[]}`), 0o644); err != nil {
		t.Fatal(err)
	}
	ocDir := filepath.Join(e.home, ".config", "opencode")
	if err := os.MkdirAll(ocDir, 0o755); err != nil {
		t.Fatal(err)
	}
	ocLink := filepath.Join(ocDir, "opencode.json")
	_ = os.Remove(ocLink)
	if symErr := os.Symlink(ocTarget, ocLink); symErr == nil {
		if _, err := patchInstructions(e, ocLink, true); err == nil {
			t.Fatal("expected patchInstructions to refuse symlink target")
		}
		if got := readFile(t, ocTarget); got != `{"instructions":[]}` {
			t.Fatalf("opencode symlink target modified: %q", got)
		}
	}
}

func TestInjectTargetsMCPFieldAndScopes(t *testing.T) {
	home := t.TempDir()
	dataDir := t.TempDir()
	t.Setenv("USERPROFILE", home)
	t.Setenv("HOME", home)
	t.Setenv("LOCALAPPDATA", filepath.Join(home, "appdata"))
	t.Setenv("RSRS_DATA_DIR", dataDir)
	t.Setenv("RSRS_RPC_PORT", "15169")

	e := injectHome{home: home, localData: filepath.Join(home, "appdata"), mode: "normal"}
	if changed, err := injectOne(e, "claude"); err != nil || !changed {
		t.Fatalf("injectOne claude: changed=%v err=%v", changed, err)
	}
	byID := map[string]injectTarget{}
	for _, item := range injectTargets(e) {
		byID[item.ID] = item
	}
	for _, unmanaged := range []string{"generic", "zcode"} {
		if byID[unmanaged].MCP != nil {
			t.Fatalf("expected nil MCP for %s, got %+v", unmanaged, byID[unmanaged].MCP)
		}
	}
	if byID["claude"].MCP == nil || byID["claude"].MCP.State != "absent" {
		t.Fatalf("expected absent MCP for claude, got %+v", byID["claude"].MCP)
	}
	if byID["claude"].State != "stale" {
		t.Fatalf("expected stale target.State when prompt is fresh but MCP is absent, got %q", byID["claude"].State)
	}

	m, err := host.New()
	if err != nil {
		t.Fatalf("host.New: %v", err)
	}
	d := &desktop{m: m}
	ctx := context.Background()

	// Pre-write malformed Claude MCP JSON; InjectSet(scope=prompt) must fail before touching CLAUDE.md
	claudeMD := filepath.Join(home, ".claude", "CLAUDE.md")
	if err := os.Remove(claudeMD); err != nil {
		t.Fatal(err)
	}
	claudeJSON := filepath.Join(home, ".claude.json")
	if err := os.WriteFile(claudeJSON, []byte(`{bad`), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := d.InjectSet(ctx, "claude", true, false, "prompt"); err == nil {
		t.Fatal("expected InjectSet(prompt) to fail on malformed MCP JSON")
	}
	if _, err := os.Stat(claudeMD); !os.IsNotExist(err) {
		t.Fatal("CLAUDE.md should not be written when MCP validation fails")
	}
	if err := os.Remove(claudeJSON); err != nil {
		t.Fatal(err)
	}

	// InjectSet(scope=prompt) must roll back prompt if MCP write fails
	if err := os.WriteFile(claudeMD, []byte("# user prompt\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	origHook := writeAtomicHook
	writeAtomicHook = func(path string, data []byte, mode os.FileMode) error {
		if strings.HasSuffix(path, ".claude.json") {
			return errors.New("mcp commit failed")
		}
		return origHook(path, data, mode)
	}
	if _, err := d.InjectSet(ctx, "claude", true, false, "prompt"); err == nil {
		t.Fatal("expected InjectSet(prompt) to fail when MCP commit fails")
	}
	writeAtomicHook = origHook
	if got := readFile(t, claudeMD); got != "# user prompt\n" {
		t.Fatalf("CLAUDE.md not rolled back after MCP commit failure: %q", got)
	}

	// scope="plugin" with enable=false must fail explicitly
	if _, err := d.InjectSet(ctx, "codex", false, false, "plugin"); err == nil {
		t.Fatal("expected InjectSet(codex, false, plugin) to reject disable")
	}

	// scope="prompt" installs both prompt and MCP config
	res, err := d.InjectSet(ctx, "claude", true, false, "prompt")
	if err != nil {
		t.Fatalf("InjectSet(prompt, enable): %v", err)
	}
	if res["changed"] != true {
		t.Fatalf("expected changed=true, got %v", res)
	}
	byID = map[string]injectTarget{}
	for _, item := range injectTargets(e) {
		byID[item.ID] = item
	}
	if byID["claude"].State != "fresh" || byID["claude"].MCP == nil || byID["claude"].MCP.State != "fresh" {
		t.Fatalf("expected fresh prompt+MCP after InjectSet(prompt), got state=%q mcp=%+v", byID["claude"].State, byID["claude"].MCP)
	}
	if _, err := json.Marshal(byID["claude"]); err != nil {
		t.Fatal(err)
	}

	// scope="mcp" removes only MCP config, leaving prompt intact
	if _, err := d.InjectSet(ctx, "claude", false, false, "mcp"); err != nil {
		t.Fatalf("InjectSet(mcp, disable): %v", err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "none" {
		t.Fatalf("expected MCP state=none after scope=mcp disable, got %+v", got)
	}
	if got := checkState(claudeMD, "block", e.instructions()); got != "fresh" {
		t.Fatalf("expected prompt intact after scope=mcp disable, got %q", got)
	}

	// scope="all" installs both, then scope="prompt" disable removes both
	if _, err := d.InjectSet(ctx, "claude", true, false, "all"); err != nil {
		t.Fatalf("InjectSet(all, enable): %v", err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "fresh" {
		t.Fatalf("expected fresh MCP after scope=all enable, got %+v", got)
	}
	if _, err := d.InjectSet(ctx, "claude", false, false, "prompt"); err != nil {
		t.Fatalf("InjectSet(prompt, disable): %v", err)
	}
	if got := probeMCP(e, "claude"); got == nil || got.State != "none" {
		t.Fatalf("expected MCP state=none after scope=prompt disable, got %+v", got)
	}
	if got := checkState(claudeMD, "block", e.instructions()); got != "none" {
		t.Fatalf("expected prompt removed after scope=prompt disable, got %q", got)
	}

	// OpenCode combined scope=prompt enable & disable must preserve both instructions and mcp.respire + big ints
	opencodePath := filepath.Join(home, ".config", "opencode", "opencode.json")
	if err := os.MkdirAll(filepath.Dir(opencodePath), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(opencodePath, []byte(`{"userId":9007199254740993,"instructions":["~/other.md"]}`), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := d.InjectSet(ctx, "opencode", true, false, "prompt"); err != nil {
		t.Fatalf("InjectSet(opencode, prompt, enable): %v", err)
	}
	ocRaw := readFile(t, opencodePath)
	if !strings.Contains(ocRaw, "9007199254740993") {
		t.Fatalf("opencode integer precision lost:\n%s", ocRaw)
	}
	ocCfg := readJSONObject(t, opencodePath)
	if instr, _ := ocCfg["instructions"].([]any); len(instr) != 2 {
		t.Fatalf("opencode instructions lost after InjectSet(prompt): %v", ocCfg)
	}
	if got := probeMCP(e, "opencode"); got == nil || got.State != "fresh" {
		t.Fatalf("opencode MCP not fresh after InjectSet(prompt): %+v", got)
	}
	if _, err := d.InjectSet(ctx, "opencode", false, false, "prompt"); err != nil {
		t.Fatalf("InjectSet(opencode, prompt, disable): %v", err)
	}
	ocCfg = readJSONObject(t, opencodePath)
	if instr, _ := ocCfg["instructions"].([]any); len(instr) != 1 {
		t.Fatalf("opencode instructions not removed on disable: %v", ocCfg)
	}
	if got := probeMCP(e, "opencode"); got == nil || got.State != "none" {
		t.Fatalf("opencode MCP not removed on disable: %+v", got)
	}

	if got := e.runtimeMCPURL(); got != defaultRuntimeMCPURL {
		t.Fatalf("default runtimeMCPURL = %q", got)
	}

	// Hook-driven hosts (codex, dsh, pi) reject prompt scope and expose plugin + MCP status via InjectTargetsView
	for _, hookHost := range []string{"codex", "dsh", "pi"} {
		if _, err := d.InjectSet(ctx, hookHost, true, false, "prompt"); err == nil {
			t.Fatalf("expected InjectSet(%s, prompt) to be rejected", hookHost)
		}
	}
	if _, err := d.InjectSet(ctx, "codex", true, false, "mcp"); err != nil {
		t.Fatalf("InjectSet(codex, mcp, enable): %v", err)
	}
	if _, err := d.InjectSet(ctx, "dsh", true, false, "mcp"); err != nil {
		t.Fatalf("InjectSet(dsh, mcp, enable): %v", err)
	}
	if _, err := d.InjectSet(ctx, "pi", true, false, "mcp"); err == nil {
		t.Fatal("expected InjectSet(pi, mcp) to be rejected")
	}
	view, err := d.InjectTargetsView(ctx)
	if err != nil {
		t.Fatalf("InjectTargetsView: %v", err)
	}
	viewByID := map[string]injectTarget{}
	for _, item := range view["targets"].([]injectTarget) {
		viewByID[item.ID] = item
	}
	for _, id := range []string{"codex", "dsh"} {
		row := viewByID[id]
		if row.Mode != "plugin" || row.MCP == nil || row.MCP.State != "fresh" {
			t.Fatalf("expected plugin+fresh MCP for %s, got %+v", id, row)
		}
	}
	if row := viewByID["pi"]; row.Mode != "plugin" || row.MCP != nil {
		t.Fatalf("expected plugin+nil MCP for pi, got %+v", row)
	}
	if _, err := d.InjectSet(ctx, "codex", false, false, "mcp"); err != nil {
		t.Fatalf("InjectSet(codex, mcp, disable): %v", err)
	}
	if _, err := d.InjectSet(ctx, "dsh", false, false, "mcp"); err != nil {
		t.Fatalf("InjectSet(dsh, mcp, disable): %v", err)
	}
}
