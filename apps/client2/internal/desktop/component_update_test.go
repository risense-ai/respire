package desktop

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
	"respire-client2/internal/i18n"
)

const (
	updateCatalogURL = "https://api.github.com/repos/risense-ai/respire/releases?per_page=100&page=1"
	updateReleases   = "https://github.com/risense-ai/respire/releases"
	monorepoAssets   = updateReleases + "/download/client2-v"
	legacyAssets     = "https://github.com/risense-ai/respire-client2/releases/download/v"
	updateFilename   = "respire-windows-amd64.exe"
	dev31            = "2.0.0-dev.31"
	dev32            = "2.0.0-dev.32"
	dev33            = "2.0.0-dev.33"
)

type updateFixture struct {
	version     string
	artifactURL string // Identity declared in the manifest.
}

var (
	bridgeUpdate   = updateFixture{dev32, legacyAssets + dev32 + "/" + updateFilename}
	monorepoUpdate = updateFixture{dev33, monorepoAssets + dev33 + "/" + updateFilename}
)

func (f updateFixture) assetURL(name string) string { return monorepoAssets + f.version + "/" + name }
func (f updateFixture) payload() []byte             { return []byte("synthetic installer for " + f.version) }

type publishedUpdate struct {
	host.ReleaseInfo
	PublishedAt string `json:"published_at"`
}

type updateResponse struct {
	status int
	body   []byte
}

type fakeUpdateServer struct {
	catalog   []publishedUpdate
	responses map[string]updateResponse
	requests  []string
}

func newFakeUpdateServer(t *testing.T, fixtures ...updateFixture) *fakeUpdateServer {
	t.Helper()
	s := &fakeUpdateServer{responses: make(map[string]updateResponse)}
	for _, f := range fixtures {
		payload := f.payload()
		digest := sha256.Sum256(payload)
		release := manifestRelease{Version: f.version, Artifacts: []manifestArtifact{{
			Filename: updateFilename, URL: f.artifactURL, Size: int64(len(payload)),
			SHA256: base64.StdEncoding.EncodeToString(digest[:]),
		}}}
		dev := strings.Contains(f.version, "-dev.")
		manifest := updateManifest{SchemaVersion: 1}
		if dev {
			manifest.Dev = release
		} else {
			manifest.Stable = release
		}
		encoded, err := json.Marshal(manifest)
		if err != nil {
			t.Fatal(err)
		}
		manifestURL, assetURL := f.assetURL(updateManifestAsset), f.assetURL(updateFilename)
		s.responses[manifestURL] = updateResponse{http.StatusOK, encoded}
		s.responses[assetURL] = updateResponse{http.StatusOK, payload}
		s.catalog = append(s.catalog, publishedUpdate{
			ReleaseInfo: host.ReleaseInfo{Tag: "client2-v" + f.version, Prerelease: dev, Assets: []host.ReleaseAsset{
				{Name: updateManifestAsset, URL: manifestURL}, {Name: updateFilename, URL: assetURL},
			}},
			PublishedAt: "2026-11-25T00:00:00Z",
		})
	}
	return s
}

func (s *fakeUpdateServer) RoundTrip(req *http.Request) (*http.Response, error) {
	address := req.URL.String()
	s.requests = append(s.requests, address)
	reply, ok := s.responses[address]
	if !ok {
		if address != updateCatalogURL {
			return nil, fmt.Errorf("unexpected request: %s", address)
		}
		body, err := json.Marshal(s.catalog)
		if err != nil {
			return nil, err
		}
		reply = updateResponse{http.StatusOK, body}
	}
	return &http.Response{StatusCode: reply.status, ContentLength: int64(len(reply.body)), Body: io.NopCloser(bytes.NewReader(reply.body))}, nil
}

func (s *fakeUpdateServer) provider(channel string) releaseProvider {
	return newReleaseProvider(&http.Client{Transport: s}, func() host.Preferences { return host.Preferences{ClientChannel: channel} })
}

func (s *fakeUpdateServer) assertRequests(t *testing.T, want ...string) {
	t.Helper()
	if !slices.Equal(s.requests, want) {
		t.Fatalf("requests = %q, want %q", s.requests, want)
	}
}

func windowsUpdateRequest(version string) updater.CheckRequest {
	return updater.CheckRequest{CurrentVersion: version, Platform: "windows", Arch: "amd64"}
}

func assertIntactDownload(t *testing.T, p releaseProvider, release *updater.Release, want []byte) {
	t.Helper()
	var out bytes.Buffer
	var written, total int64
	err := p.Download(t.Context(), release, &out, func(n, size int64) { written, total = n, size })
	if err != nil || !bytes.Equal(out.Bytes(), want) {
		t.Fatalf("Download() = %q, %v, want %q", out.Bytes(), err, want)
	}
	size := int64(len(want))
	if written != size || total != size {
		t.Fatalf("final progress = (%d, %d), want (%d, %d)", written, total, size, size)
	}
}

func TestComponentDesktopManifestAndArtifactStayOnOneRelease(t *testing.T) {
	legacy := updateFixture{"2.0.0", legacyAssets + "2.0.0/" + updateFilename}
	mono := updateFixture{"2.0.0", monorepoAssets + "2.0.0/" + updateFilename}
	manifestURL, assetURL := mono.assetURL(updateManifestAsset), mono.assetURL(updateFilename)
	for _, tc := range []struct {
		name         string
		fixture      updateFixture
		directStatus int
	}{
		{"valid", legacy, http.StatusOK},
		{"valid-monorepo-url", mono, http.StatusOK},
		{"mirror-fallback", mono, http.StatusBadGateway},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := newFakeUpdateServer(t, tc.fixture)
			want := []string{updateCatalogURL, manifestURL, assetURL}
			if tc.directStatus != http.StatusOK {
				mirrorURL := "https://gh-proxy.com/" + assetURL
				s.responses[mirrorURL] = s.responses[assetURL]
				s.responses[assetURL] = updateResponse{tc.directStatus, nil}
				want = append(want, mirrorURL)
			}
			p := s.provider("stable")
			release, err := p.Check(t.Context(), windowsUpdateRequest("1.0.0"))
			if err != nil || release == nil || release.Version != tc.fixture.version {
				t.Fatalf("Check() = %+v, %v, want %s", release, err, tc.fixture.version)
			}
			assertIntactDownload(t, p, release, tc.fixture.payload())
			s.assertRequests(t, want...)
		})
	}
	for _, tc := range []struct {
		name     string
		setup    func(*fakeUpdateServer)
		requests []string
	}{
		{"catalog-error", func(s *fakeUpdateServer) {
			s.responses[updateCatalogURL] = updateResponse{http.StatusServiceUnavailable, nil}
		}, []string{updateCatalogURL}},
		{"missing-manifest", func(s *fakeUpdateServer) {
			s.catalog[0].Assets = s.catalog[0].Assets[1:]
		}, []string{updateCatalogURL}},
		{"invalid-manifest", func(s *fakeUpdateServer) {
			s.responses[manifestURL] = updateResponse{http.StatusOK, []byte("null")}
		}, []string{updateCatalogURL, manifestURL}},
		{"foreign-asset", func(s *fakeUpdateServer) {
			s.catalog[0].Assets[1].URL = legacy.artifactURL
		}, []string{updateCatalogURL, manifestURL}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := newFakeUpdateServer(t, mono)
			tc.setup(s)
			release, err := s.provider("stable").Check(t.Context(), windowsUpdateRequest("1.0.0"))
			if err == nil || release != nil {
				t.Fatalf("Check() = %+v, %v, want rejection", release, err)
			}
			s.assertRequests(t, tc.requests...)
		})
	}
}

func TestDevUpdaterMigration(t *testing.T) {
	for _, tc := range []struct {
		name, current string
		catalog       []updateFixture
		want          updateFixture
	}{
		{"legacy-bridge", dev31, []updateFixture{bridgeUpdate}, bridgeUpdate},
		{"monorepo-with-bridge-listed", dev32, []updateFixture{bridgeUpdate, monorepoUpdate}, monorepoUpdate},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := newFakeUpdateServer(t, tc.catalog...)
			p := s.provider("dev")
			release, err := p.Check(t.Context(), windowsUpdateRequest(tc.current))
			if err != nil || release == nil || release.Version != tc.want.version || release.Channel != "dev" {
				t.Fatalf("Check() = %+v, %v, want Dev release %s", release, err, tc.want.version)
			}
			assertIntactDownload(t, p, release, tc.want.payload())
			s.assertRequests(t, updateCatalogURL, tc.want.assetURL(updateManifestAsset), tc.want.assetURL(updateFilename))
		})
	}
}

func TestDevUpdaterPrimaryComponentReleaseCoexistence(t *testing.T) {
	s := newFakeUpdateServer(t, bridgeUpdate, monorepoUpdate)
	release, err := host.PrimaryComponentRelease(t.Context(), &http.Client{Transport: s}, "client2", "dev")
	if err != nil || release == nil || release.Tag != "client2-v"+dev33 {
		t.Fatalf("PrimaryComponentRelease() = %+v, %v, want dev.33", release, err)
	}
	s.assertRequests(t, updateCatalogURL)
}

func TestShippedDev31LegacyOnlyURLContractModel(t *testing.T) {
	// Model the exact URL accepted by client2-v2.0.0-dev.31 for a selected component release.
	for _, tc := range []struct {
		fixture  updateFixture
		accepted bool
	}{
		{bridgeUpdate, true}, {monorepoUpdate, false},
	} {
		wantURL := "https://github.com/risense-ai/respire-client2/releases/download/v" + tc.fixture.version + "/" + updateFilename
		if got := tc.fixture.artifactURL == wantURL; got != tc.accepted {
			t.Errorf("dev.31 model accepts %q = %t, want %t", tc.fixture.artifactURL, got, tc.accepted)
		}
	}
}

func TestDevUpdaterRejectsInvalidArtifactIdentity(t *testing.T) {
	for _, tc := range []struct{ name, artifactURL, cause string }{
		{"foreign-repo", strings.Replace(monorepoUpdate.artifactURL, "/respire/", "/other/", 1), i18n.Message71e1860911aeece1},
		{"untrusted-scheme", strings.Replace(monorepoUpdate.artifactURL, "https:", "http:", 1), i18n.Message5ce7153f319d5aea},
		{"untrusted-host", strings.Replace(monorepoUpdate.artifactURL, "github.com", "example.org", 1), i18n.Message5ce7153f319d5aea},
		{"empty-url", "", i18n.Message199157d950af577d},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := newFakeUpdateServer(t, bridgeUpdate, updateFixture{dev33, tc.artifactURL})
			release, err := s.provider("dev").Check(t.Context(), windowsUpdateRequest(dev31))
			if release != nil || err == nil {
				t.Fatalf("Check() = %+v, %v, want identity rejection", release, err)
			}
			if cause := errors.Unwrap(err); cause == nil || cause.Error() != tc.cause {
				t.Fatalf("Check() cause = %v, want %q", cause, tc.cause)
			}
			if !strings.Contains(err.Error(), tc.cause) || !strings.Contains(err.Error(), updateReleases) {
				t.Fatalf("Check() error = %v, want %q and recovery URL %s", err, tc.cause, updateReleases)
			}
			s.assertRequests(t, updateCatalogURL, monorepoUpdate.assetURL(updateManifestAsset))
		})
	}
}

func TestComponentDesktopRejectsCorruptDownloads(t *testing.T) {
	stable := updateFixture{"2.0.0", legacyAssets + "2.0.0/" + updateFilename}
	for _, tc := range []struct {
		fixture          updateFixture
		channel, current string
	}{
		{stable, "stable", "1.0.0"}, {bridgeUpdate, "dev", dev31}, {monorepoUpdate, "dev", dev32},
	} {
		f := tc.fixture
		t.Run(f.version, func(t *testing.T) {
			s := newFakeUpdateServer(t, f)
			assetURL := f.assetURL(updateFilename)
			tampered := bytes.Clone(s.responses[assetURL].body)
			tampered[0] ^= 1
			s.responses[assetURL] = updateResponse{http.StatusOK, tampered}
			p := s.provider(tc.channel)
			release, err := p.Check(t.Context(), windowsUpdateRequest(tc.current))
			if err != nil || release == nil || release.Version != f.version {
				t.Fatalf("Check() = %+v, %v, want %s", release, err, f.version)
			}
			var out bytes.Buffer
			downloadErr := p.Download(t.Context(), release, &out, func(int64, int64) {})
			if downloadErr == nil || !strings.Contains(downloadErr.Error(), "digest mismatch") || int64(out.Len()) != release.Artifact.Size {
				t.Fatalf("Download() wrote %d of %d bytes, error = %v, want full size and digest rejection", out.Len(), release.Artifact.Size, downloadErr)
			}
			s.assertRequests(t, updateCatalogURL, f.assetURL(updateManifestAsset), assetURL)
		})
	}
}

func TestComponentDesktopRejectsPartialDownload(t *testing.T) {
	f := updateFixture{"2.0.0", legacyAssets + "2.0.0/" + updateFilename}
	s := newFakeUpdateServer(t, f)
	assetURL := f.assetURL(updateFilename)
	payload := s.responses[assetURL].body
	s.responses[assetURL] = updateResponse{http.StatusOK, payload[:len(payload)-1]}
	p := s.provider("stable")
	release, err := p.Check(t.Context(), windowsUpdateRequest("1.0.0"))
	if err != nil || release == nil {
		t.Fatalf("Check() = %+v, %v, want %s", release, err, f.version)
	}
	var out bytes.Buffer
	downloadErr := p.Download(t.Context(), release, &out, func(int64, int64) {})
	if downloadErr == nil || out.Len() != len(payload)-1 {
		t.Fatalf("Download() wrote %d bytes, error = %v, want a rejected partial download", out.Len(), downloadErr)
	}
	s.assertRequests(t, updateCatalogURL, f.assetURL(updateManifestAsset), assetURL)
}

func TestManifestCheckAndDownloadHonorMirrorCandidates(t *testing.T) {
	mono := updateFixture{"2.0.0", monorepoAssets + "2.0.0/" + updateFilename}
	manifestURL, assetURL := mono.assetURL(updateManifestAsset), mono.assetURL(updateFilename)
	s := newFakeUpdateServer(t, mono)
	customMirror := "https://mirror.example.com/"
	s.responses[customMirror+manifestURL] = updateResponse{http.StatusBadGateway, nil}
	s.responses["https://gh-proxy.com/"+manifestURL] = s.responses[manifestURL]
	s.responses[manifestURL] = updateResponse{http.StatusBadGateway, nil}
	s.responses[customMirror+assetURL] = s.responses[assetURL]
	s.responses[assetURL] = updateResponse{http.StatusBadGateway, nil}
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "client.json"), []byte(`{"github_mirror":"https://mirror.example.com"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	manager := &host.Manager{DataRoot: root}
	p := newReleaseProvider(
		&http.Client{Transport: s},
		func() host.Preferences { return host.Preferences{ClientChannel: "stable"} },
		manager.GitHubDownloadCandidates,
	)
	release, err := p.Check(t.Context(), windowsUpdateRequest("1.0.0"))
	if err != nil || release == nil || release.Version != mono.version {
		t.Fatalf("Check() = %+v, %v, want %s", release, err, mono.version)
	}
	assertIntactDownload(t, p, release, mono.payload())
	s.assertRequests(
		t,
		updateCatalogURL,
		customMirror+manifestURL,
		manifestURL,
		"https://gh-proxy.com/"+manifestURL,
		customMirror+assetURL,
	)
}
