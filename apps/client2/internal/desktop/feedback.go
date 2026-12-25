package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"strings"
	"time"
)

const (
	feedbackMaxBody = 16 << 10
	feedbackMaxDesc = 4000
)

type feedbackLaunchInput struct {
	AgentID            string                `json:"agentId"`
	IssueType          string                `json:"issueType"`
	Description        string                `json:"description"`
	IncludeDiagnostics bool                  `json:"includeDiagnostics"`
	AllowStar          bool                  `json:"allowStar"`
	ClientErrors       []feedbackClientError `json:"clientErrors,omitempty"`
}

type feedbackOpenInput struct {
	IssueType          string                `json:"issueType"`
	Description        string                `json:"description"`
	IncludeDiagnostics bool                  `json:"includeDiagnostics"`
	ClientErrors       []feedbackClientError `json:"clientErrors,omitempty"`
}

type feedbackPromptInput struct {
	IssueType          string                `json:"issueType"`
	Description        string                `json:"description"`
	IncludeDiagnostics bool                  `json:"includeDiagnostics"`
	AllowStar          bool                  `json:"allowStar"`
	ClientErrors       []feedbackClientError `json:"clientErrors,omitempty"`
}

func (d *desktop) openExternalFeedbackURL(targetURL string) error {
	if d.openFeedbackURL != nil {
		return d.openFeedbackURL(targetURL)
	}
	if d.app == nil || d.app.Browser == nil {
		return errors.New("desktop browser opener unavailable")
	}
	return d.app.Browser.OpenURL(targetURL)
}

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
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": cleanDisplayText(err.Error())})
	}
	switch r.URL.Path {
	case "/api/feedback-context":
		if r.Method != http.MethodGet {
			writeError(http.StatusMethodNotAllowed, errors.New("method not allowed"))
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
		defer cancel()
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": scrubDesktopResult(d.buildFeedbackContext(ctx))})
		return true

	case "/api/feedback-prompt":
		var input feedbackPromptInput
		if err := decodeClientJSON(w, r, feedbackMaxBody, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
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
		} else if runes := []rune(desc); len(runes) > feedbackMaxDesc {
			desc = string(runes[:feedbackMaxDesc])
		}
		var diagPtr *feedbackDiagnostics
		if input.IncludeDiagnostics {
			ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			diag := d.buildFeedbackDiagnostics(ctx)
			cancel()
			home, _ := os.UserHomeDir()
			diag.ClientErrors = sanitizeClientErrors(input.ClientErrors, home)
			diagPtr = &diag
		}
		json.NewEncoder(w).Encode(map[string]any{
			"ok":     true,
			"result": map[string]any{"prompt": buildFeedbackPrompt(issueType, desc, diagPtr, input.AllowStar)},
		})
		return true

	case "/api/feedback-launch":
		var input feedbackLaunchInput
		if err := decodeClientJSON(w, r, feedbackMaxBody, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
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
		if runes := []rune(desc); len(runes) > feedbackMaxDesc {
			desc = string(runes[:feedbackMaxDesc])
		}
		spec, ok := findFeedbackAgentSpec(input.AgentID)
		if !ok {
			writeError(http.StatusBadRequest, errors.New("unsupported AI assistant"))
			return true
		}
		binary, found := resolveFeedbackAgentBinary(spec)
		if !found {
			err := fmt.Errorf("%s CLI is not installed on PATH", spec.name)
			d.telemetry.action(d, "feedback.launch_fail."+classifyTelemetryErr(err))
			writeError(http.StatusBadRequest, err)
			return true
		}
		var diagPtr *feedbackDiagnostics
		if input.IncludeDiagnostics {
			ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
			diag := d.buildFeedbackDiagnostics(ctx)
			cancel()
			home, _ := os.UserHomeDir()
			diag.ClientErrors = sanitizeClientErrors(input.ClientErrors, home)
			diagPtr = &diag
		}
		prompt := buildFeedbackPrompt(issueType, desc, diagPtr, input.AllowStar)
		promptPath, err := writeFeedbackPromptFile(prompt)
		if err != nil {
			d.telemetry.action(d, "feedback.launch_fail."+classifyTelemetryErr(err))
			writeError(http.StatusInternalServerError, err)
			return true
		}
		if err := launchFeedbackAgent(binary, promptPath); err != nil {
			d.telemetry.action(d, "feedback.launch_fail."+classifyTelemetryErr(err))
			writeError(http.StatusInternalServerError, err)
			return true
		}
		d.telemetry.action(d, "feedback.launch_ok")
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
		if err := decodeClientJSON(w, r, feedbackMaxBody, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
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
		if err := d.openExternalFeedbackURL(targetURL); err != nil {
			writeError(http.StatusInternalServerError, err)
			return true
		}
		d.telemetry.action(d, "feedback.open_github")
		json.NewEncoder(w).Encode(map[string]any{
			"ok":     true,
			"result": map[string]any{"url": targetURL},
		})
		return true
	}
	return false
}
