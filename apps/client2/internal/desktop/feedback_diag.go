package desktop

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"

	"respire-client2/internal/host"
)

const (
	feedbackRepoSlug  = "risense-ai/respire"
	feedbackRepoURL   = "https://github.com/risense-ai/respire"
	feedbackIssuesURL = "https://github.com/risense-ai/respire/issues/new"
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

type feedbackClientError struct {
	At      string `json:"at,omitempty"`
	Kind    string `json:"kind,omitempty"`
	Route   string `json:"route,omitempty"`
	Status  int    `json:"status,omitempty"`
	Path    string `json:"path,omitempty"`
	Message string `json:"message"`
}

type feedbackDiagnostics struct {
	ClientVersion    string                `json:"clientVersion"`
	Platform         string                `json:"platform"`
	Connected        bool                  `json:"connected"`
	Managed          bool                  `json:"managed"`
	RuntimeVersion   string                `json:"runtimeVersion,omitempty"`
	Capabilities     []string              `json:"capabilities,omitempty"`
	Engine           string                `json:"engine,omitempty"`
	ActiveModel      string                `json:"activeModel,omitempty"`
	ProxyMode        string                `json:"proxyMode,omitempty"`
	LanEnabled       bool                  `json:"lanEnabled"`
	HealthError      string                `json:"healthError,omitempty"`
	RecentOperations []feedbackOperation   `json:"recentOperations,omitempty"`
	ClientErrors     []feedbackClientError `json:"clientErrors,omitempty"`
}

type feedbackContext struct {
	Agents      []feedbackAgent     `json:"agents"`
	GHAvailable bool                `json:"ghAvailable"`
	RepoURL     string              `json:"repoUrl"`
	Diagnostics feedbackDiagnostics `json:"diagnostics"`
}

var (
	urlUserInfoRe    = regexp.MustCompile(`(https?://)[^/\s@]+@`)
	lanTokenRe       = regexp.MustCompile(`rsrs_lan_[a-zA-Z0-9_-]+`)
	authHeaderRe     = regexp.MustCompile(`(?i)(["']?authorization["']?\s*[:=]\s*)(?:"[^"]*"|'[^']*'|(?i:(?:basic|bearer|digest|token|negotiate)\s+)?[^\s,;"'}\]\)]+)`)
	bearerRe         = regexp.MustCompile(`(?i)\bbearer\s+[a-zA-Z0-9._~+/=-]+`)
	secretKeyValueRe = regexp.MustCompile(`(?i)(["']?[a-z0-9_.-]*(?:token|secret|password|passwd|api[_-]?key)[a-z0-9_.-]*["']?\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;"'}\]\)]+)`)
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
	text = lanTokenRe.ReplaceAllString(text, "<redacted-lan-token>")
	text = authHeaderRe.ReplaceAllString(text, "${1}<redacted>")
	text = bearerRe.ReplaceAllString(text, "Bearer <redacted>")
	text = secretKeyValueRe.ReplaceAllString(text, "${1}<redacted>")
	if runes := []rune(text); len(runes) > 500 {
		text = string(runes[:500]) + "..."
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

func sanitizeClientErrors(in []feedbackClientError, homeDir string) []feedbackClientError {
	if len(in) == 0 {
		return nil
	}
	if len(in) > 8 {
		in = in[len(in)-8:]
	}
	out := make([]feedbackClientError, 0, len(in))
	for _, item := range in {
		msg := sanitizeFeedbackText(item.Message, homeDir)
		if msg == "" {
			continue
		}
		at := strings.TrimSpace(item.At)
		if len(at) > 40 {
			at = at[:40]
		}
		kind := strings.TrimSpace(item.Kind)
		if len(kind) > 24 {
			kind = kind[:24]
		}
		out = append(out, feedbackClientError{
			At:      at,
			Kind:    kind,
			Route:   sanitizeFeedbackText(item.Route, homeDir),
			Status:  item.Status,
			Path:    sanitizeFeedbackText(item.Path, homeDir),
			Message: msg,
		})
	}
	if len(out) == 0 {
		return nil
	}
	return out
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
