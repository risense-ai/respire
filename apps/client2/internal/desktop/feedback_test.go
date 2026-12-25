package desktop

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"

	"respire-client2/internal/host"
)

func TestSanitizeFeedbackText(t *testing.T) {
	home := `C:\Users\alice`
	raw := `failed reading C:\Users\alice\.rsrs\log with Authorization: Bearer super-secret-token and Authorization: Basic dXNlcjpwYXNz and access_token=tok_123 refresh_token: ref_456 client_secret=sec_789 {"token": "json_secret", "api-key": "k_abc"} and rsrs_lan_abcdef123456 at https://user:pass@example.com/api`
	got := sanitizeFeedbackText(raw, home)
	if strings.Contains(got, "alice") {
		t.Fatalf("expected home path redacted, got %q", got)
	}
	for _, secret := range []string{
		"super-secret-token",
		"dXNlcjpwYXNz",
		"tok_123",
		"ref_456",
		"sec_789",
		"json_secret",
		"k_abc",
		"rsrs_lan_abcdef123456",
		"user:pass",
		"user:",
		"https://user",
	} {
		if strings.Contains(got, secret) {
			t.Fatalf("expected secret %q redacted, got %q", secret, got)
		}
	}
	if !strings.Contains(got, "~") {
		t.Fatalf("expected ~ replacement for home dir, got %q", got)
	}
}

func TestBuildFeedbackPrompt(t *testing.T) {
	diag := &feedbackDiagnostics{
		ClientVersion:  "2.0.1",
		Platform:       "windows/amd64",
		Connected:      true,
		RuntimeVersion: "2.0.3",
		Engine:         "cpu",
	}

	bugWithStar := buildFeedbackPrompt("bug", "Model switch stalls at verify", diag, true)
	for _, want := range []string{
		"Issue Type**: bug",
		"Model switch stalls at verify",
		"Sanitized Client Diagnostics Snapshot",
		"\"runtimeVersion\": \"2.0.3\"",
		"Never read or leak sensitive data",
		"bug_report.yml",
		"gh issue create --repo risense-ai/respire",
		"gh api -X PUT /user/starred/risense-ai/respire",
	} {
		if !strings.Contains(bugWithStar, want) {
			t.Errorf("bugWithStar missing %q", want)
		}
	}

	featureNoStar := buildFeedbackPrompt("feature", "Add global hotkey for quickpanel", nil, false)
	if strings.Contains(featureNoStar, "Sanitized Client Diagnostics Snapshot") {
		t.Error("expected diagnostics omitted when nil")
	}
	if strings.Contains(featureNoStar, "gh api -X PUT") {
		t.Error("expected no star PUT command when allowStar is false")
	}
	if !strings.Contains(featureNoStar, "feature_request.yml") || !strings.Contains(featureNoStar, "Do NOT star the repository") {
		t.Error("featureNoStar missing feature template or opt-out rule")
	}
}

func TestBuildFeedbackGitHubURL(t *testing.T) {
	diag := &feedbackDiagnostics{
		ClientVersion:  "2.0.1",
		RuntimeVersion: "2.0.3",
		Platform:       "windows/amd64",
	}
	bugURL := buildFeedbackGitHubURL("bug", "Crash on startup\nmore details", diag)
	if !strings.HasPrefix(bugURL, "https://github.com/risense-ai/respire/issues/new?") {
		t.Fatalf("unexpected bug URL prefix: %q", bugURL)
	}
	parsed, err := url.Parse(bugURL)
	if err != nil {
		t.Fatal(err)
	}
	if parsed.Query().Get("template") != "bug_report.yml" {
		t.Errorf("expected bug_report.yml template, got %q", parsed.Query().Get("template"))
	}
	if parsed.Query().Get("title") != "[Bug]: Crash on startup" {
		t.Errorf("unexpected title: %q", parsed.Query().Get("title"))
	}
	if !strings.Contains(parsed.Query().Get("environment"), "Client2 2.0.1") {
		t.Errorf("unexpected environment: %q", parsed.Query().Get("environment"))
	}

	longDesc := strings.Repeat("a very long bug report description ", 150)
	trimmed := buildFeedbackGitHubURL("feature", longDesc, diag)
	if len(trimmed) > feedbackMaxURL {
		t.Fatalf("expected URL capped <= %d bytes, got %d", feedbackMaxURL, len(trimmed))
	}
	if !strings.HasPrefix(trimmed, "https://github.com/risense-ai/respire/issues/new?") {
		t.Fatalf("unexpected trimmed URL prefix: %q", trimmed)
	}
}

func TestFeedbackRoutes(t *testing.T) {
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Endpoint = "http://127.0.0.1:0"
	m.Root = t.TempDir()
	d := &desktop{m: m}
	handler := d.handler(http.NotFoundHandler())

	// GET /api/feedback-context returns expected envelope.
	req := httptest.NewRequest(http.MethodGet, "/api/feedback-context", nil)
	rec := httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("feedback-context status = %d, body = %s", rec.Code, rec.Body.String())
	}
	var ctxResp struct {
		OK     bool            `json:"ok"`
		Result feedbackContext `json:"result"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &ctxResp); err != nil {
		t.Fatal(err)
	}
	if !ctxResp.OK || ctxResp.Result.RepoURL != feedbackRepoURL || len(ctxResp.Result.Agents) == 0 {
		t.Fatalf("unexpected feedback-context response: %+v", ctxResp)
	}

	// POST /api/feedback-launch without client header is rejected.
	body := `{"agentId":"claude","issueType":"bug","description":"test","includeDiagnostics":false,"allowStar":false}`
	req = httptest.NewRequest(http.MethodPost, "/api/feedback-launch", strings.NewReader(body))
	req.Header.Set("Content-Type", "application/json")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusForbidden {
		t.Fatalf("expected 403 without X-Respire-Client, got %d", rec.Code)
	}

	// POST /api/feedback-launch rejects unsupported agent.
	badBody := `{"agentId":"unknown","issueType":"bug","description":"test","includeDiagnostics":false,"allowStar":false}`
	req = httptest.NewRequest(http.MethodPost, "/api/feedback-launch", strings.NewReader(badBody))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("expected 400 for unsupported agent, got %d: %s", rec.Code, rec.Body.String())
	}

	// POST /api/feedback-open-github fails explicitly when no browser opener is configured.
	openPayload, _ := json.Marshal(feedbackOpenInput{
		IssueType:          "feature",
		Description:        "Quick issue shortcut",
		IncludeDiagnostics: true,
	})
	req = httptest.NewRequest(http.MethodPost, "/api/feedback-open-github", bytes.NewReader(openPayload))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusInternalServerError {
		t.Fatalf("expected 500 without browser opener, got %d: %s", rec.Code, rec.Body.String())
	}

	// POST /api/feedback-open-github invokes opener with the pre-filled GitHub URL.
	var openedURL string
	d.openFeedbackURL = func(u string) error {
		openedURL = u
		return nil
	}
	req = httptest.NewRequest(http.MethodPost, "/api/feedback-open-github", bytes.NewReader(openPayload))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Respire-Client", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("feedback-open-github status = %d, body = %s", rec.Code, rec.Body.String())
	}
	var openResp struct {
		OK     bool `json:"ok"`
		Result struct {
			URL string `json:"url"`
		} `json:"result"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &openResp); err != nil {
		t.Fatal(err)
	}
	if !openResp.OK || !strings.HasPrefix(openResp.Result.URL, feedbackIssuesURL) || openedURL != openResp.Result.URL {
		t.Fatalf("unexpected open-github response: resp=%+v opened=%q", openResp, openedURL)
	}

	// POST /api/feedback-prompt generates prompts with and without diagnostics/star.
	for _, tc := range []struct {
		name      string
		input     feedbackPromptInput
		wantParts []string
		omitParts []string
	}{
		{
			name:  "bug_with_diag_and_star",
			input: feedbackPromptInput{IssueType: "bug", Description: "Sync stuck", IncludeDiagnostics: true, AllowStar: true},
			wantParts: []string{
				"Issue Type**: bug",
				"Sync stuck",
				"Sanitized Client Diagnostics Snapshot",
				"gh api -X PUT /user/starred/risense-ai/respire",
			},
		},
		{
			name: "bug_with_sanitized_client_errors_and_rune_truncation",
			input: feedbackPromptInput{
				IssueType:          "bug",
				Description:        strings.Repeat("a", feedbackMaxDesc-1) + "\u4e2d\u6587",
				IncludeDiagnostics: true,
				AllowStar:          false,
				ClientErrors: []feedbackClientError{
					{Kind: "http", Status: 416, Path: "/api/test", Message: "HTTP 416 access_token=tok_secret"},
				},
			},
			wantParts: []string{
				`"clientErrors"`,
				`"status": 416`,
				`access_token=\u003credacted\u003e`,
			},
			omitParts: []string{
				"tok_secret",
				"\ufffd",
			},
		},
		{
			name:  "feature_empty_desc_no_diag_no_star",
			input: feedbackPromptInput{IssueType: "feature", Description: "", IncludeDiagnostics: false, AllowStar: false},
			wantParts: []string{
				"Issue Type**: feature",
				"(No description provided)",
				"Do NOT star the repository",
			},
			omitParts: []string{
				"Sanitized Client Diagnostics Snapshot",
				"gh api -X PUT",
			},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			payload, _ := json.Marshal(tc.input)
			req := httptest.NewRequest(http.MethodPost, "/api/feedback-prompt", bytes.NewReader(payload))
			req.Header.Set("Content-Type", "application/json")
			req.Header.Set("X-Respire-Client", "1")
			rec := httptest.NewRecorder()
			handler.ServeHTTP(rec, req)
			if rec.Code != http.StatusOK {
				t.Fatalf("feedback-prompt status = %d, body = %s", rec.Code, rec.Body.String())
			}
			var resp struct {
				OK     bool `json:"ok"`
				Result struct {
					Prompt string `json:"prompt"`
				} `json:"result"`
			}
			if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
				t.Fatal(err)
			}
			if !resp.OK {
				t.Fatalf("expected ok=true, got %s", rec.Body.String())
			}
			for _, w := range tc.wantParts {
				if !strings.Contains(resp.Result.Prompt, w) {
					t.Errorf("prompt missing %q", w)
				}
			}
			for _, o := range tc.omitParts {
				if strings.Contains(resp.Result.Prompt, o) {
					t.Errorf("prompt should omit %q", o)
				}
			}
		})
	}
}
