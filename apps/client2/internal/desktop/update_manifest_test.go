package desktop

import (
	"slices"
	"strings"
	"testing"
)

func TestArtifactURLs(t *testing.T) {
	const filename = "respire-windows-amd64.exe"
	for _, fixture := range []struct{ version, url string }{
		{"2.0.0-dev.32", "https://github.com/risense-ai/respire-client2/releases/download/v2.0.0-dev.32/" + filename},
		{"2.0.0-dev.33", "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0-dev.33/" + filename},
	} {
		t.Run(fixture.version, func(t *testing.T) {
			item := manifestArtifact{Filename: filename, URL: fixture.url, Size: 1, SHA256: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}
			want := []string{"https://gh-proxy.com/" + fixture.url, fixture.url}
			if urls, err := artifactURLs(item, fixture.version, filename); err != nil || !slices.Equal(urls, want) {
				t.Fatalf("artifactURLs() = %q, %v, want %q", urls, err, want)
			}
			for _, tc := range []struct {
				name   string
				mutate func(*manifestArtifact)
			}{
				{"foreign-filename", func(a *manifestArtifact) { a.Filename = "other.exe" }},
				{"foreign-filename-in-url", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, filename, "other.exe", 1) }},
				{"cross-version-url", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, fixture.version, "2.0.0-dev.31", 1) }},
				{"foreign-repo", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, "/risense-ai/", "/foreign-owner/", 1) }},
				{"non-https", func(a *manifestArtifact) { a.URL = "http" + strings.TrimPrefix(a.URL, "https") }},
				{"missing-sha256", func(a *manifestArtifact) { a.SHA256 = "" }},
				{"negative-size", func(a *manifestArtifact) { a.Size = -1 }},
			} {
				t.Run(tc.name, func(t *testing.T) {
					invalid := item
					tc.mutate(&invalid)
					if urls, err := artifactURLs(invalid, fixture.version, filename); err == nil || len(urls) != 0 {
						t.Fatalf("artifactURLs() = %q, %v, want rejection", urls, err)
					}
				})
			}
		})
	}
}
