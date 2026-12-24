package desktop

import (
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const feedbackMaxURL = 2000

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
		encoded, _ := json.MarshalIndent(diag, "", "  ")
		b.Write(encoded)
		b.WriteString("\n```\n\n")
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
