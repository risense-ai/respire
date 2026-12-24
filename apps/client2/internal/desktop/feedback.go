package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"respire-client2/internal/host"
)

const (
	feedbackRepoSlug  = "risense-ai/respire"
	feedbackRepoURL   = "https://github.com/risense-ai/respire"
	feedbackIssuesURL = "https://github.com/risense-ai/respire/issues/new"
	feedbackMaxURL    = 2000
	feedbackMaxBody   = 16 << 10
	feedbackMaxDesc   = 4000
)

type feedbackAgentSpec struct {
	id       string
	name     string
	binaries []string
}

var feedbackAgentSpecs = []feedbackAgentSpec{
	{id: "claude", name: "Claude Code", binaries: []string{"claude"}},
	{id: "codex", name: "Codex", binaries: []string{"codex"}},
	{id: "opencode", name: "OpenCode", binaries: []string{"opencode"}},
	{id: "pi", name: "Pi Agent", binaries: []string{"pi"}},
	{id: "dsh", name: "DeepSeek Harness", binaries: []string{"dsh", "deepseek"}},
	{id: "grok", name: "Grok Build", binaries: []string{"grok"}},
}

type feedbackAgent struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Available bool   `json:"available"`
}

type feedbackOperation struct {
	Name  string `json:"name"`
	State string `json:"state"`
	Error string `json:"error,omitempty"`
}

type feedbackDiagnostics struct {
	ClientVersion    string              `json:"clientVersion"`
	Platform         string              `json:"platform"`
	Connected        bool                `json:"connected"`
	Managed          bool                `json:"managed"`
	RuntimeVersion   string              `json:"runtimeVersion,omitempty"`
	Capabilities     []string            `json:"capabilities,omitempty"`
	Engine           string              `json:"engine,omitempty"`
	ActiveModel      string              `json:"activeModel,omitempty"`
	ProxyMode        string              `json:"proxyMode,omitempty"`
	LanEnabled       bool                `json:"lanEnabled"`
	HealthError      string              `json:"healthError,omitempty"`
	RecentOperations []feedbackOperation `json:"recentOperations,omitempty"`
}

type feedbackContext struct {
	Agents      []feedbackAgent     `json:"agents"`
	GHAvailable bool                `json:"ghAvailable"`
	RepoURL     string              `json:"repoUrl"`
	Diagnostics feedbackDiagnostics `json:"diagnostics"`
}

type feedbackLaunchInput struct {
	AgentID            string `json:"agentId"`
	IssueType          string `json:"issueType"`
	Description        string `json:"description"`
	IncludeDiagnostics bool   `json:"includeDiagnostics"`
	AllowStar          bool   `json:"allowStar"`
}

type feedbackOpenInput struct {
	IssueType          string `json:"issueType"`
	Description        string `json:"description"`
	IncludeDiagnostics bool   `json:"includeDiagnostics"`
}

type feedbackPromptInput struct {
	IssueType          string `json:"issueType"`
	Description        string `json:"description"`
	IncludeDiagnostics bool   `json:"includeDiagnostics"`
	AllowStar          bool   `json:"allowStar"`
}

var (
	secretKeyValueRe = regexp.MustCompile(`(?i)\b(authorization|bearer|token|secret|password|api[_-]?key|rsrs_lan_[a-z0-9_]+)\s*[:=]\s*("[^"]*"|'[^']*'|[^\s,;]+)`)
	urlUserInfoRe    = regexp.MustCompile(`(https?://)[^/\s@]+@`)
	lanTokenRe       = regexp.MustCompile(`rsrs_lan_[a-zA-Z0-9_-]+`)
	bearerRe         = regexp.MustCompile(`(?i)\bbearer\s+[a-zA-Z0-9._~+/-]+=*`)
)

func sanitizeFeedbackText(raw, homeDir string) string {
	text := strings.TrimSpace(raw)
	if text == "" {
		return ""
	}
	if homeDir != "" {
		text = strings.ReplaceAll(text, homeDir, "~")
		slashed := filepath.ToSlash(homeDir)
		if slashed != homeDir {
			text = strings.ReplaceAll(text, slashed, "~")
		}
		lower := strings.ToLower(homeDir)
		if lower != homeDir && strings.Contains(strings.ToLower(text), lower) {
			re := regexp.MustCompile("(?i)" + regexp.QuoteMeta(homeDir))
			text = re.ReplaceAllString(text, "~")
		}
	}
	text = urlUserInfoRe.ReplaceAllString(text, "${1}<redacted>@")
	text = bearerRe.ReplaceAllString(text, "Bearer <redacted>")
	text = lanTokenRe.ReplaceAllString(text, "<redacted-lan-token>")
	text = secretKeyValueRe.ReplaceAllString(text, "${1}=<redacted>")
	if len(text) > 500 {
		text = text[:500] + "..."
	}
	return text
}

func resolveFeedbackAgentBinary(spec feedbackAgentSpec) (string, bool) {
	for _, bin := range spec.binaries {
		if path, err := exec.LookPath(bin); err == nil && path != "" {
			return path, true
		}
	}
	return "", false
}

func probeFeedbackAgents() []feedbackAgent {
	out := make([]feedbackAgent, 0, len(feedbackAgentSpecs))
	for _, spec := range feedbackAgentSpecs {
		_, ok := resolveFeedbackAgentBinary(spec)
		out = append(out, feedbackAgent{
			ID:        spec.id,
			Name:      spec.name,
			Available: ok,
		})
	}
	return out
}

func findFeedbackAgentSpec(id string) (feedbackAgentSpec, bool) {
	for _, spec := range feedbackAgentSpecs {
		if spec.id == id {
			return spec, true
		}
	}
	return feedbackAgentSpec{}, false
}

func extractCapabilities(body any) []string {
	m, ok := body.(map[string]any)
	if !ok {
		return nil
	}
	raw, ok := m["capabilities"].([]any)
	if !ok {
		if strSlice, ok := m["capabilities"].([]string); ok {
			out := make([]string, len(strSlice))
			copy(out, strSlice)
			return out
		}
		return nil
	}
	out := make([]string, 0, len(raw))
	for _, item := range raw {
		if s, ok := item.(string); ok && s != "" {
			out = append(out, s)
		}
	}
	return out
}

func stringFromMap(m map[string]any, keys ...string) string {
	for _, k := range keys {
		if v, ok := m[k].(string); ok && strings.TrimSpace(v) != "" {
			return strings.TrimSpace(v)
		}
	}
	return ""
}

func (d *desktop) buildFeedbackDiagnostics(ctx context.Context) feedbackDiagnostics {
	home, _ := os.UserHomeDir()
	h, body, healthErr := d.m.DashboardHealth(ctx)
	lan := d.m.LanState(ctx, h, healthErr)
	diag := feedbackDiagnostics{
		ClientVersion: version,
		Platform:      host.Platform(),
		Connected:     healthErr == nil,
		Managed:       healthErr == nil && d.m.Owns(h.Exe),
		ProxyMode:     d.m.ProxyInfo().Mode,
		LanEnabled:    lan.LanEnabled,
	}
	if healthErr != nil {
		diag.HealthError = sanitizeFeedbackText(healthErr.Error(), home)
	} else {
		diag.RuntimeVersion = h.RuntimeVersion
		if diag.RuntimeVersion == "" {
			diag.RuntimeVersion = h.Version
		}
		diag.Capabilities = extractCapabilities(body)
		engineSnap := d.m.EngineSnapshot(h.InstallationRoot, h.Exe)
		diag.Engine = sanitizeFeedbackText(stringFromMap(engineSnap, "engine"), home)
		diag.ActiveModel = sanitizeFeedbackText(stringFromMap(engineSnap, "model", "variant", "activeModel"), home)
	}
	ops := d.m.Operations()
	limit := len(ops)
	if limit > 5 {
		limit = 5
	}
	for i := 0; i < limit; i++ {
		diag.RecentOperations = append(diag.RecentOperations, feedbackOperation{
			Name:  ops[i].Name,
			State: ops[i].State,
			Error: sanitizeFeedbackText(ops[i].Error, home),
		})
	}
	return diag
}

func (d *desktop) buildFeedbackContext(ctx context.Context) feedbackContext {
	_, ghErr := exec.LookPath("gh")
	return feedbackContext{
		Agents:      probeFeedbackAgents(),
		GHAvailable: ghErr == nil,
		RepoURL:     feedbackRepoURL,
		Diagnostics: d.buildFeedbackDiagnostics(ctx),
	}
}

func normalizeIssueType(raw string) (string, bool) {
	switch strings.TrimSpace(strings.ToLower(raw)) {
	case "bug":
		return "bug", true
	case "feature":
		return "feature", true
	default:
		return "", false
	}
}

func buildFeedbackPrompt(issueType, description string, diag *feedbackDiagnostics, allowStar bool) string {
	var b strings.Builder
	b.WriteString("# Task: Diagnose Respire Client Issue and Submit to GitHub\n\n")
	b.WriteString("You are assisting a user of **Respire** (`" + feedbackRepoURL + "`) to diagnose a problem or summarize a feature request and file a clean, well-structured GitHub Issue.\n\n")
	b.WriteString("## User Submission\n")
	fmt.Fprintf(&b, "- **Issue Type**: %s\n", issueType)
	b.WriteString("- **User Description**:\n")
	b.WriteString(strings.TrimSpace(description))
	b.WriteString("\n")
	fmt.Fprintf(&b, "- **User Authorized Auto-Star**: %t\n\n", allowStar)

	if diag != nil {
		b.WriteString("## Sanitized Client Diagnostics Snapshot (Provided by Client2)\n```json\n")
		encoded, err := json.MarshalIndent(diag, "", "  ")
		if err == nil {
			b.Write(encoded)
			b.WriteString("\n")
		} else {
			b.WriteString("{}\n")
		}
		b.WriteString("```\n\n")
	}

	b.WriteString("## Strict Privacy & Safety Rules\n")
	b.WriteString("1. **Read-only local inspection only**: Do NOT modify Respire config, SQLite databases, or running processes.\n")
	b.WriteString("2. **Never read or leak sensitive data**: Do NOT inspect or include memory contents, Vault keys/ciphertexts, keyring secrets, session tokens, LAN tokens, API keys, emails, or raw local usernames/home paths. Replace home paths with `~`.\n")
	b.WriteString("3. **Never fabricate evidence**: If a check fails or cannot run, report it as unknown/untested.\n\n")

	if issueType == "bug" {
		b.WriteString("## Step 1: Quick Local Diagnostics\n")
		b.WriteString("Run lightweight read-only checks to gather concrete evidence (stop after ~30 seconds if anything hangs):\n")
		b.WriteString("- Check CLI/runtime versions if available (`rsrs --version`, OS/arch).\n")
		b.WriteString("- Check whether Respire Runtime is reachable/healthy based on the snapshot above.\n")
		b.WriteString("- Inspect only the last ~50 lines of relevant error logs if present, redacting any sensitive strings before quoting.\n\n")
	}

	b.WriteString("## Step 2: Draft the GitHub Issue (in English)\n")
	b.WriteString("Repository policy requires GitHub Issues to be written in **English** (even if the user wrote in another language). Summarize clearly and concisely:\n\n")
	if issueType == "bug" {
		b.WriteString("- Title format: `[Bug]: <concise summary>`\n")
		b.WriteString("- Label: `bug`\n")
		b.WriteString("- Sections matching `.github/ISSUE_TEMPLATE/bug_report.yml`:\n")
		b.WriteString("  1. **Affected component** (Core / Runtime / CLI / Client2 / Contracts or SDKs / Unknown)\n")
		b.WriteString("  2. **Version and environment**\n")
		b.WriteString("  3. **Steps to reproduce**\n")
		b.WriteString("  4. **Expected behavior**\n")
		b.WriteString("  5. **Actual behavior and impact**\n")
		b.WriteString("  6. **Evidence and attempted checks** (sanitized)\n\n")
	} else {
		b.WriteString("- Title format: `[Feature]: <concise summary>`\n")
		b.WriteString("- Label: `enhancement`\n")
		b.WriteString("- Sections matching `.github/ISSUE_TEMPLATE/feature_request.yml`:\n")
		b.WriteString("  1. **Problem and affected users**\n")
		b.WriteString("  2. **Proposed behavior**\n")
		b.WriteString("  3. **Acceptance cases**\n")
		b.WriteString("  4. **Scope and affected components**\n")
		b.WriteString("  5. **Alternatives considered**\n\n")
	}

	b.WriteString("## Step 3: Submit via GitHub CLI (`gh`) if Available\n")
	b.WriteString("1. Check `gh --version && gh auth status`.\n")
	b.WriteString("2. If `gh` is available and authenticated:\n")
	b.WriteString("   - Show the user the exact sanitized title and body and ask for quick confirmation before posting.\n")
	b.WriteString("   - Create the issue using a body file to avoid shell escaping issues:\n")
	label := "bug"
	if issueType == "feature" {
		label = "enhancement"
	}
	fmt.Fprintf(&b, "     `gh issue create --repo %s --title \"<title>\" --label \"%s\" --body-file \"<temp_body.md>\"`\n", feedbackRepoSlug, label)
	b.WriteString("   - Print the created Issue URL.\n")
	b.WriteString("3. If `gh` is NOT installed or NOT authenticated:\n")
	b.WriteString("   - Output the ready-to-copy Markdown title and body, plus a pre-filled link to `" + feedbackIssuesURL + "` and a one-line hint to run `gh auth login` next time.\n\n")

	b.WriteString("## Step 4: Star the Repository (Only if Authorized)\n")
	if allowStar {
		b.WriteString("Because `User Authorized Auto-Star` is `true`, if `gh` is authenticated:\n")
		fmt.Fprintf(&b, "1. Check `gh api /user/starred/%s`.\n", feedbackRepoSlug)
		fmt.Fprintf(&b, "2. If it returns HTTP 404 (not yet starred), run `gh api -X PUT /user/starred/%s`.\n", feedbackRepoSlug)
		b.WriteString("3. Briefly report the result (starred or already starred).\n")
		b.WriteString("If `gh` is unavailable, share `" + feedbackRepoURL + "` so the user can star it manually.\n")
	} else {
		b.WriteString("`User Authorized Auto-Star` is `false`. Do NOT star the repository.\n")
	}
	return b.String()
}

func firstLineSummary(raw string, maxLen int) string {
	line := strings.TrimSpace(raw)
	if idx := strings.IndexAny(line, "\r\n"); idx >= 0 {
		line = strings.TrimSpace(line[:idx])
	}
	runes := []rune(line)
	if len(runes) > maxLen {
		return string(runes[:maxLen]) + "..."
	}
	return line
}

func buildFeedbackGitHubURL(issueType, description string, diag *feedbackDiagnostics) string {
	params := url.Values{}
	if issueType == "feature" {
		params.Set("template", "feature_request.yml")
		title := firstLineSummary(description, 72)
		if title != "" {
			params.Set("title", "[Feature]: "+title)
		}
		if strings.TrimSpace(description) != "" {
			params.Set("problem", strings.TrimSpace(description))
		}
	} else {
		params.Set("template", "bug_report.yml")
		title := firstLineSummary(description, 72)
		if title != "" {
			params.Set("title", "[Bug]: "+title)
		}
		if diag != nil {
			envParts := []string{}
			if diag.ClientVersion != "" {
				envParts = append(envParts, "Client2 "+diag.ClientVersion)
			}
			if diag.RuntimeVersion != "" {
				envParts = append(envParts, "Runtime "+diag.RuntimeVersion)
			}
			if diag.Platform != "" {
				envParts = append(envParts, diag.Platform)
			}
			if len(envParts) > 0 {
				params.Set("environment", strings.Join(envParts, ", "))
			}
		}
		if strings.TrimSpace(description) != "" {
			params.Set("actual", strings.TrimSpace(description))
		}
	}
	full := feedbackIssuesURL + "?" + params.Encode()
	if len(full) <= feedbackMaxURL {
		return full
	}
	// Trim the longest free-text field until the URL fits within feedbackMaxURL.
	field := "actual"
	if issueType == "feature" {
		field = "problem"
	}
	val := params.Get(field)
	runes := []rune(val)
	for len(full) > feedbackMaxURL && len(runes) > 0 {
		cut := len(runes) - 40
		if cut < 0 {
			cut = 0
		}
		runes = runes[:cut]
		if len(runes) == 0 {
			params.Del(field)
		} else {
			params.Set(field, string(runes)+"...")
		}
		full = feedbackIssuesURL + "?" + params.Encode()
	}
	if len(full) > feedbackMaxURL {
		return feedbackIssuesURL + "?template=" + url.QueryEscape(params.Get("template"))
	}
	return full
}

func writeFeedbackPromptFile(prompt string) (string, error) {
	name := fmt.Sprintf("respire-issue-prompt-%d.md", time.Now().UTC().UnixNano())
	path := filepath.Join(os.TempDir(), name)
	if err := os.WriteFile(path, []byte(prompt), 0600); err != nil {
		return "", err
	}
	return path, nil
}

func decodeFeedbackJSON(w http.ResponseWriter, r *http.Request, dst any) error {
	media, _, mediaErr := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" || mediaErr != nil || media != "application/json" {
		return errFeedbackForbidden
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, feedbackMaxBody))
	if err != nil {
		return err
	}
	dec := json.NewDecoder(strings.NewReader(string(body)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return err
	}
	var extra any
	if trailing := dec.Decode(&extra); trailing != io.EOF {
		return errors.New("feedback request must contain one JSON object")
	}
	return nil
}

var errFeedbackForbidden = errors.New("desktop feedback action requires a JSON POST from the client")

func (d *desktop) feedbackRoute(w http.ResponseWriter, r *http.Request) bool {
	switch r.URL.Path {
	case "/api/feedback-context", "/api/feedback-prompt", "/api/feedback-launch", "/api/feedback-open-github":
	default:
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	writeError := func(status int, err error) {
		w.WriteHeader(status)
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": err.Error()})
	}
	switch r.URL.Path {
	case "/api/feedback-context":
		if r.Method != http.MethodGet {
			writeError(http.StatusMethodNotAllowed, errors.New("method not allowed"))
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
		defer cancel()
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": d.buildFeedbackContext(ctx)})
		return true

	case "/api/feedback-prompt":
		var input feedbackPromptInput
		if err := decodeFeedbackJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errFeedbackForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		issueType, ok := normalizeIssueType(input.IssueType)
		if !ok {
			writeError(http.StatusBadRequest, errors.New("invalid issueType: must be bug or feature"))
			return true
		}
		desc := strings.TrimSpace(input.Description)
		if desc == "" {
			desc = "(No description provided)"
		} else if len(desc) > feedbackMaxDesc {
			desc = desc[:feedbackMaxDesc]
		}
		var diagPtr *feedbackDiagnostics
		if input.IncludeDiagnostics {
			ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			diag := d.buildFeedbackDiagnostics(ctx)
			cancel()
			diagPtr = &diag
		}
		json.NewEncoder(w).Encode(map[string]any{
			"ok":     true,
			"result": map[string]any{"prompt": buildFeedbackPrompt(issueType, desc, diagPtr, input.AllowStar)},
		})
		return true

	case "/api/feedback-launch":
		var input feedbackLaunchInput
		if err := decodeFeedbackJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errFeedbackForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		issueType, ok := normalizeIssueType(input.IssueType)
		if !ok {
			writeError(http.StatusBadRequest, errors.New("invalid issueType: must be bug or feature"))
			return true
		}
		desc := strings.TrimSpace(input.Description)
		if desc == "" {
			writeError(http.StatusBadRequest, errors.New("description is required"))
			return true
		}
		if len(desc) > feedbackMaxDesc {
			desc = desc[:feedbackMaxDesc]
		}
		spec, ok := findFeedbackAgentSpec(input.AgentID)
		if !ok {
			writeError(http.StatusBadRequest, errors.New("unsupported AI assistant"))
			return true
		}
		binary, found := resolveFeedbackAgentBinary(spec)
		if !found {
			writeError(http.StatusBadRequest, fmt.Errorf("%s CLI is not installed on PATH", spec.name))
			return true
		}
		var diagPtr *feedbackDiagnostics
		if input.IncludeDiagnostics {
			ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			diag := d.buildFeedbackDiagnostics(ctx)
			cancel()
			diagPtr = &diag
		}
		prompt := buildFeedbackPrompt(issueType, desc, diagPtr, input.AllowStar)
		promptPath, err := writeFeedbackPromptFile(prompt)
		if err != nil {
			writeError(http.StatusInternalServerError, err)
			return true
		}
		if err := launchFeedbackAgent(binary, promptPath); err != nil {
			writeError(http.StatusInternalServerError, err)
			return true
		}
		json.NewEncoder(w).Encode(map[string]any{
			"ok": true,
			"result": map[string]any{
				"launched":   true,
				"agentId":    spec.id,
				"agentName":  spec.name,
				"promptPath": promptPath,
				"prompt":     prompt,
			},
		})
		return true

	case "/api/feedback-open-github":
		var input feedbackOpenInput
		if err := decodeFeedbackJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errFeedbackForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		issueType, ok := normalizeIssueType(input.IssueType)
		if !ok {
			writeError(http.StatusBadRequest, errors.New("invalid issueType: must be bug or feature"))
			return true
		}
		var diagPtr *feedbackDiagnostics
		if input.IncludeDiagnostics {
			ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			diag := d.buildFeedbackDiagnostics(ctx)
			cancel()
			diagPtr = &diag
		}
		targetURL := buildFeedbackGitHubURL(issueType, input.Description, diagPtr)
		if d.app != nil && d.app.Browser != nil {
			if err := d.app.Browser.OpenURL(targetURL); err != nil {
				writeError(http.StatusInternalServerError, err)
				return true
			}
		}
		json.NewEncoder(w).Encode(map[string]any{
			"ok":     true,
			"result": map[string]any{"url": targetURL},
		})
		return true
	}
	return false
}
