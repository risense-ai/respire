package host

import (
	"encoding/json"
	"net/url"
	"path/filepath"
	"strings"
	"unicode/utf8"
)

const defaultGitHubMirror = "https://gh-proxy.com/"

func mirrorURL(rawURL string) string {
	if strings.HasPrefix(rawURL, "https://github.com/") || strings.HasPrefix(rawURL, "https://api.github.com/") {
		return defaultGitHubMirror + rawURL
	}
	return rawURL
}

func normalizeGitHubMirror(raw string) (string, bool) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", false
	}
	u, err := url.Parse(trimmed)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" ||
		u.User != nil || u.ForceQuery || u.RawQuery != "" || strings.Contains(trimmed, "#") {
		return "", false
	}
	return strings.TrimRight(trimmed, "/") + "/", true
}

func (m *Manager) preferredGitHubMirror() string {
	if m == nil || strings.TrimSpace(m.DataRoot) == "" {
		return ""
	}
	data, err := deviceConfigBytes(filepath.Join(m.DataRoot, "client.json"))
	if err != nil || len(data) == 0 || !utf8.Valid(data) {
		return ""
	}
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(data, &fields); err != nil || fields == nil {
		return ""
	}
	raw, ok := fields["github_mirror"]
	if !ok {
		return ""
	}
	var value string
	if err := json.Unmarshal(raw, &value); err != nil {
		return ""
	}
	normalized, ok := normalizeGitHubMirror(value)
	if !ok {
		return ""
	}
	return normalized
}

// GitHubDownloadCandidates returns ordered download URLs honoring any configured mirror.
func (m *Manager) GitHubDownloadCandidates(rawURL string) []string {
	return m.githubDownloadCandidates(rawURL)
}

func (m *Manager) githubDownloadCandidates(rawURL string) []string {
	if !strings.HasPrefix(rawURL, "https://github.com/") && !strings.HasPrefix(rawURL, "https://api.github.com/") {
		return []string{rawURL}
	}
	var out []string
	seen := make(map[string]struct{}, 3)
	add := func(candidate string) {
		if _, dup := seen[candidate]; dup {
			return
		}
		seen[candidate] = struct{}{}
		out = append(out, candidate)
	}
	if pref := m.preferredGitHubMirror(); pref != "" {
		add(pref + rawURL)
	}
	add(rawURL)
	add(defaultGitHubMirror + rawURL)
	return out
}
