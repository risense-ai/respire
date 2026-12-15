package main

import (
	"crypto/sha256"
	"encoding/hex"
	"net/http"
	"strings"
	"testing"
)

func TestParseManifestAndSelectTarget(t *testing.T) {
	sum := sha256.Sum256([]byte("payload"))
	hexSum := hex.EncodeToString(sum[:])

	raw := `{
		"schemaVersion": 1,
		"channel": "stable",
		"version": "2.0.0",
		"publishedAt": "2026-12-15T00:00:00Z",
		"mirrors": [
			{"id": "ghfast", "prefix": "https://ghfast.top/"},
			{"id": "bad-http", "prefix": "http://insecure.example.com/"}
		],
		"targets": {
			"windows-amd64": {
				"url": "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0/respire-windows-amd64.exe",
				"sha256": "` + hexSum + `",
				"size": 1024,
				"kind": "exe"
			}
		}
	}`

	m, err := ParseManifest([]byte(raw), false)
	if err != nil {
		t.Fatalf("ParseManifest failed: %v", err)
	}
	if len(m.Mirrors) != 1 || m.Mirrors[0].ID != "ghfast" {
		t.Fatalf("expected only https mirror, got %+v", m.Mirrors)
	}
	target, key, err := m.SelectTarget("windows", "amd64")
	if err != nil {
		t.Fatalf("SelectTarget failed: %v", err)
	}
	if key != "windows-amd64" || target.Size != 1024 {
		t.Fatalf("unexpected target: %s %+v", key, target)
	}
	if _, _, err := m.SelectTarget("linux", "amd64"); err == nil {
		t.Fatal("expected error for missing platform target")
	}
}

func TestParseManifestRejectsInvalid(t *testing.T) {
	cases := []struct {
		name string
		raw  string
	}{
		{"bad_schema", `{"schemaVersion":2,"targets":{"linux-amd64":{"url":"https://a/b","sha256":"` + strings.Repeat("a", 64) + `","size":10}}}`},
		{"http_target", `{"schemaVersion":1,"targets":{"linux-amd64":{"url":"http://example.com/b","sha256":"` + strings.Repeat("a", 64) + `","size":10}}}`},
		{"empty_host", `{"schemaVersion":1,"targets":{"linux-amd64":{"url":"https:///b","sha256":"` + strings.Repeat("a", 64) + `","size":10}}}`},
		{"bad_sha", `{"schemaVersion":1,"targets":{"linux-amd64":{"url":"https://example.com/b","sha256":"xyz","size":10}}}`},
		{"zero_size", `{"schemaVersion":1,"targets":{"linux-amd64":{"url":"https://example.com/b","sha256":"` + strings.Repeat("a", 64) + `","size":0}}}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := ParseManifest([]byte(tc.raw), false); err == nil {
				t.Fatalf("expected error for %s", tc.name)
			}
		})
	}

	client := NewHTTPClient(false)
	req, _ := http.NewRequest(http.MethodGet, "http://127.0.0.1/downgrade", nil)
	prev, _ := http.NewRequest(http.MethodGet, "https://rsrs.rs/installer-manifest.json", nil)
	if err := client.CheckRedirect(req, []*http.Request{prev}); err == nil {
		t.Fatal("expected CheckRedirect to reject http downgrade")
	}
}
