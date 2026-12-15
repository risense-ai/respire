package host

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) {
	return f(r)
}

func makeResponse(status int, body []byte) *http.Response {
	return &http.Response{
		StatusCode: status,
		Header:     make(http.Header),
		Body:       io.NopCloser(bytes.NewReader(body)),
	}
}

func TestNormalizeAndPreferredGitHubMirror(t *testing.T) {
	if got, ok := normalizeGitHubMirror("https://ghfast.top"); !ok || got != "https://ghfast.top/" {
		t.Fatalf("unexpected normalize result: %q %v", got, ok)
	}
	for _, bad := range []string{"", "http://ghfast.top/", "https:///path", "https://user@ghfast.top/", "https://ghfast.top/?a=1", "https://ghfast.top/#frag"} {
		if _, ok := normalizeGitHubMirror(bad); ok {
			t.Fatalf("expected invalid mirror %q to be rejected", bad)
		}
	}

	dataDir := t.TempDir()
	m := &Manager{DataRoot: dataDir}
	if got := m.preferredGitHubMirror(); got != "" {
		t.Fatalf("expected empty mirror when client.json missing, got %q", got)
	}

	clientPath := filepath.Join(dataDir, "client.json")
	corrupt := "{corrupt-json"
	if err := os.WriteFile(clientPath, []byte(corrupt), 0600); err != nil {
		t.Fatal(err)
	}
	if got := m.preferredGitHubMirror(); got != "" {
		t.Fatalf("expected empty mirror on corrupt client.json, got %q", got)
	}
	if raw, err := os.ReadFile(clientPath); err != nil || string(raw) != corrupt {
		t.Fatalf("expected corrupt client.json untouched, got %q err=%v", string(raw), err)
	}

	if err := os.WriteFile(clientPath, []byte(`{"allow_lan":true,"github_mirror":"https://ghfast.top"}`), 0600); err != nil {
		t.Fatal(err)
	}
	candidates := m.githubDownloadCandidates("https://github.com/risense-ai/respire/releases/download/v1/rsrs")
	want := []string{
		"https://ghfast.top/https://github.com/risense-ai/respire/releases/download/v1/rsrs",
		"https://github.com/risense-ai/respire/releases/download/v1/rsrs",
		"https://gh-proxy.com/https://github.com/risense-ai/respire/releases/download/v1/rsrs",
	}
	if len(candidates) != len(want) {
		t.Fatalf("got %v, want %v", candidates, want)
	}
	for i := range want {
		if candidates[i] != want[i] {
			t.Fatalf("candidate[%d] = %q, want %q", i, candidates[i], want[i])
		}
	}

	// Preferred mirror matching defaultGitHubMirror must deduplicate to 2 entries
	if err := os.WriteFile(clientPath, []byte(`{"github_mirror":"https://gh-proxy.com"}`), 0600); err != nil {
		t.Fatal(err)
	}
	dedup := m.githubDownloadCandidates("https://github.com/risense-ai/respire/releases/download/v1/rsrs")
	wantDedup := []string{
		"https://gh-proxy.com/https://github.com/risense-ai/respire/releases/download/v1/rsrs",
		"https://github.com/risense-ai/respire/releases/download/v1/rsrs",
	}
	if len(dedup) != len(wantDedup) {
		t.Fatalf("expected deduplicated candidates %v, got %v", wantDedup, dedup)
	}
	for i := range wantDedup {
		if dedup[i] != wantDedup[i] {
			t.Fatalf("dedup[%d] = %q, want %q", i, dedup[i], wantDedup[i])
		}
	}
}

func TestDownloadAndFetchJSONReuseMirrorAndFallback(t *testing.T) {
	dataDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dataDir, "client.json"), []byte(`{"allow_lan":true,"github_mirror":"https://ghfast.top/"}`), 0600); err != nil {
		t.Fatal(err)
	}

	payload := []byte("valid-runtime-binary-bytes")
	sum := sha256.Sum256(payload)
	hexSum := hex.EncodeToString(sum[:])

	var visited []string
	mirrorFail := false
	mirrorBadJSON := false
	directFail := false
	client := &http.Client{
		Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
			u := r.URL.String()
			visited = append(visited, u)
			if strings.HasPrefix(u, "https://ghfast.top/") {
				if mirrorBadJSON {
					return makeResponse(http.StatusOK, []byte(`{"stale":true,"ok":"not-bool"}`)), nil
				}
				if mirrorFail {
					return makeResponse(http.StatusBadGateway, []byte("bad gateway")), nil
				}
				if strings.Contains(u, "api.github.com") || strings.HasSuffix(u, ".json") {
					return makeResponse(http.StatusOK, []byte(`{"ok":true}`)), nil
				}
				return makeResponse(http.StatusOK, payload), nil
			}
			if strings.HasPrefix(u, "https://github.com/") || strings.HasPrefix(u, "https://api.github.com/") {
				if directFail {
					return makeResponse(http.StatusBadGateway, []byte("direct blocked")), nil
				}
				if strings.Contains(u, "api.github.com") || strings.HasSuffix(u, ".json") {
					return makeResponse(http.StatusOK, []byte(`{"ok":true}`)), nil
				}
				return makeResponse(http.StatusOK, payload), nil
			}
			if strings.HasPrefix(u, "https://gh-proxy.com/") {
				return makeResponse(http.StatusOK, payload), nil
			}
			return makeResponse(http.StatusNotFound, nil), nil
		}),
	}
	m := &Manager{DataRoot: dataDir, HTTPClient: client}

	var parsed map[string]bool
	if err := m.fetchJSON(t.Context(), "https://api.github.com/repos/risense-ai/respire/releases/latest", &parsed); err != nil {
		t.Fatalf("fetchJSON via preferred mirror failed: %v", err)
	}
	if !parsed["ok"] || len(visited) != 1 || !strings.HasPrefix(visited[0], "https://ghfast.top/") {
		t.Fatalf("expected single request via preferred mirror, visited=%v", visited)
	}

	// Preferred mirror returns partially valid JSON before type error -> fallback must not retain stale keys
	visited = nil
	mirrorBadJSON = true
	var fallbackParsed map[string]bool
	if err := m.fetchJSON(t.Context(), "https://api.github.com/repos/risense-ai/respire/releases/latest", &fallbackParsed); err != nil {
		t.Fatalf("fetchJSON fallback after bad mirror JSON failed: %v", err)
	}
	if !fallbackParsed["ok"] || fallbackParsed["stale"] || len(fallbackParsed) != 1 {
		t.Fatalf("expected clean fallback map without stale key, got %+v", fallbackParsed)
	}
	mirrorBadJSON = false

	// Preferred mirror succeeds for download
	visited = nil
	dest1 := filepath.Join(t.TempDir(), "bin1")
	if err := m.download(t.Context(), "https://github.com/risense-ai/respire/releases/download/v1/rsrs", dest1, hexSum, 1<<20, false); err != nil {
		t.Fatalf("download via preferred mirror failed: %v", err)
	}
	if len(visited) != 1 || !strings.HasPrefix(visited[0], "https://ghfast.top/") {
		t.Fatalf("expected download via preferred mirror, visited=%v", visited)
	}

	// Preferred mirror fails and direct GitHub fails -> fallback to gh-proxy.com
	visited = nil
	mirrorFail = true
	directFail = true
	dest2 := filepath.Join(t.TempDir(), "bin2")
	if err := m.download(t.Context(), "https://github.com/risense-ai/respire/releases/download/v1/rsrs", dest2, hexSum, 1<<20, false); err != nil {
		t.Fatalf("fallback download failed: %v", err)
	}
	if len(visited) != 3 || !strings.HasPrefix(visited[2], "https://gh-proxy.com/") {
		t.Fatalf("expected 3-step fallback to gh-proxy.com, visited=%v", visited)
	}
	got, err := os.ReadFile(dest2)
	if err != nil || !bytes.Equal(got, payload) {
		t.Fatalf("unexpected downloaded bytes: err=%v", err)
	}

	// Verify client.json was never modified by Client2 reads
	var cfg map[string]any
	rawCfg, err := os.ReadFile(filepath.Join(dataDir, "client.json"))
	if err != nil || json.Unmarshal(rawCfg, &cfg) != nil || cfg["allow_lan"] != true || cfg["github_mirror"] != "https://ghfast.top/" {
		t.Fatalf("expected client.json preserved, got %q err=%v", string(rawCfg), err)
	}
}
