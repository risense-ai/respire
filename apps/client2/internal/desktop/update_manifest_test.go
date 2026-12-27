package desktop

import (
	"encoding/json"
	"net/http"
	"slices"
	"strings"
	"testing"

	"respire-client2/internal/host"
)

func TestManifestPrefersWindowsInstallers(t *testing.T) {
	for _, mode := range []string{"preferred", "large-installer", "absent", "other-arch", "duplicate", "oversized", "bad-digest", "bad-url"} {
		t.Run(mode, func(t *testing.T) {
			s := newFakeUpdateServer(t, monorepoUpdate)
			manifestURL := monorepoUpdate.assetURL(updateManifestAsset)
			var doc updateManifest
			if err := json.Unmarshal(s.responses[manifestURL].body, &doc); err != nil {
				t.Fatal(err)
			}
			artifact := doc.Dev.Artifacts[0]
			artifact.Filename = "respire-windows-amd64-setup.exe"
			artifact.URL = monorepoUpdate.assetURL(artifact.Filename)
			wantInstaller, wantError := true, false
			switch mode {
			case "large-installer":
				artifact.Size = 300 << 20
			case "absent":
				wantInstaller = false
			case "other-arch":
				artifact.Filename = "respire-windows-arm64-setup.exe"
				artifact.URL = monorepoUpdate.assetURL(artifact.Filename)
				wantInstaller = false
			case "duplicate":
				doc.Dev.Installers = append(doc.Dev.Installers, artifact)
				wantError = true
			case "oversized":
				artifact.Size = 512<<20 + 1
				wantError = true
			case "bad-digest":
				artifact.SHA256 = "invalid"
				wantError = true
			case "bad-url":
				artifact.URL = "https://example.com/installer.exe"
				wantError = true
			}
			if mode != "absent" {
				doc.Dev.Installers = append(doc.Dev.Installers, artifact)
			}
			encoded, err := json.Marshal(doc)
			if err != nil {
				t.Fatal(err)
			}
			s.responses[manifestURL] = updateResponse{http.StatusOK, encoded}
			s.catalog[0].Assets = append(s.catalog[0].Assets, host.ReleaseAsset{Name: artifact.Filename, URL: monorepoUpdate.assetURL(artifact.Filename)})
			r, err := s.provider("dev").Check(t.Context(), windowsUpdateRequest(dev31))
			if (err != nil) != wantError {
				t.Fatalf("Check()=%+v, %v wantError=%v", r, err, wantError)
			}
			if wantError {
				return
			}
			if isWindowsInstallerRelease(r) != wantInstaller {
				t.Fatalf("installer=%v want=%v", isWindowsInstallerRelease(r), wantInstaller)
			}
			if wantInstaller && (r.Artifact.Filename != artifact.Filename || r.Artifact.Size != artifact.Size) {
				t.Fatalf("selected=%+v want=%+v", r.Artifact, artifact)
			}
		})
	}
}

func TestArtifactURLs(t *testing.T) {
	const filename = "respire-windows-amd64.exe"
	for _, fixture := range []struct{ version, url string }{
		{"2.0.0-dev.32", "https://github.com/risense-ai/respire-client2/releases/download/v2.0.0-dev.32/" + filename},
		{"2.0.0-dev.33", "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0-dev.33/" + filename},
	} {
		t.Run(fixture.version, func(t *testing.T) {
			item := manifestArtifact{Filename: filename, URL: fixture.url, Size: 1, SHA256: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}
			if urls, err := artifactURLs(item, fixture.version, filename); err != nil || len(urls) != 2 || !slices.Contains(urls, fixture.url) {
				t.Fatalf("artifactURLs() = %q, %v, want two URLs including %q", urls, err, fixture.url)
			}
			for _, tc := range []struct {
				name   string
				mutate func(*manifestArtifact)
			}{
				{"foreign-filename-in-url", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, filename, "other.exe", 1) }},
				{"cross-version-url", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, fixture.version, "2.0.0-dev.31", 1) }},
				{"foreign-repo", func(a *manifestArtifact) { a.URL = strings.Replace(a.URL, "/risense-ai/", "/foreign-owner/", 1) }},
				{"non-https", func(a *manifestArtifact) { a.URL = "http" + strings.TrimPrefix(a.URL, "https") }},
				{"missing-sha256", func(a *manifestArtifact) { a.SHA256 = "" }},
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
