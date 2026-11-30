package desktop

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

type updateTransport func(*http.Request) (*http.Response, error)

func (f updateTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestComponentDesktopManifestAndArtifactStayOnOneRelease(t *testing.T) {
	binary := []byte("synthetic immutable installer")
	digest := sha256.Sum256(binary)
	name := host.ClientAsset("windows", "amd64")
	origin := "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0/"
	catalogURL := "https://api.github.com/repos/risense-ai/respire/releases?per_page=100&page=1"
	for _, scenario := range []string{"valid", "valid-monorepo-url", "mirror-fallback", "catalog-error", "missing-manifest", "invalid-manifest", "foreign-asset", "hash-error", "partial"} {
		t.Run(scenario, func(t *testing.T) {
			client := &http.Client{Transport: updateTransport(func(req *http.Request) (*http.Response, error) {
				reply := func(status int, raw []byte) (*http.Response, error) {
					return &http.Response{StatusCode: status, Body: io.NopCloser(bytes.NewReader(raw))}, nil
				}
				switch req.URL.String() {
				case catalogURL:
					if scenario == "catalog-error" {
						return nil, errors.New("synthetic network failure")
					}
					assets := []host.ReleaseAsset{{Name: name, URL: origin + name}}
					if scenario != "missing-manifest" {
						assets = append(assets, host.ReleaseAsset{Name: updateManifestAsset, URL: origin + updateManifestAsset})
					}
					if scenario == "foreign-asset" {
						assets[0].URL = strings.Replace(origin, "/respire/", "/respire-client2/", 1) + name
					}
					bytes, _ := json.Marshal([]any{map[string]any{
						"tag_name": "client2-v2.0.0", "published_at": "2026-11-25T00:00:00Z",
						"draft": false, "prerelease": false, "assets": assets,
					}})
					return reply(200, bytes)
				case origin + updateManifestAsset:
					if scenario == "invalid-manifest" {
						return reply(200, []byte("null"))
					}
					artifactURL := "https://github.com/risense-ai/respire-client2/releases/download/v2.0.0/" + name
					if scenario == "valid-monorepo-url" || scenario == "mirror-fallback" {
						artifactURL = origin + name
					}
					release := manifestRelease{Version: "2.0.0", Artifacts: []manifestArtifact{{
						Filename: name, URL: artifactURL,
						Size: int64(len(binary)), SHA256: base64.StdEncoding.EncodeToString(digest[:]),
					}}}
					encoded, _ := json.Marshal(updateManifest{SchemaVersion: 1, Stable: release})
					return reply(200, encoded)
				case origin + name:
					if scenario == "mirror-fallback" {
						return reply(502, nil)
					}
					if scenario == "hash-error" {
						return reply(200, bytes.Repeat([]byte("x"), len(binary)))
					}
					if scenario == "partial" {
						return reply(200, binary[:len(binary)-1])
					}
					return reply(200, binary)
				case "https://gh-proxy.com/" + origin + name:
					if scenario == "mirror-fallback" {
						return reply(200, binary)
					}
					t.Fatalf("unexpected mirror request in scenario %s", scenario)
					return nil, nil
				default:
					t.Fatalf("unexpected fallback request: %s", req.URL)
					return nil, nil
				}
			})}
			p := newReleaseProvider(client, func() host.Preferences { return host.Preferences{ClientChannel: "stable"} })
			release, err := p.Check(context.Background(), updater.CheckRequest{CurrentVersion: "1.0.0", Platform: "windows", Arch: "amd64"})
			switch scenario {
			case "valid", "valid-monorepo-url", "mirror-fallback", "hash-error", "partial":
				if err != nil || release == nil {
					t.Fatal("expected bound update", err)
				}
				var out bytes.Buffer
				err = p.Download(context.Background(), release, &out, func(int64, int64) {})
				if (scenario == "valid" || scenario == "valid-monorepo-url" || scenario == "mirror-fallback") && (err != nil || !bytes.Equal(out.Bytes(), binary)) {
					t.Fatal("exact bytes not accepted", err)
				}
				if (scenario == "hash-error" || scenario == "partial") && err == nil {
					t.Fatal("corrupted or partial downloads cannot complete")
				}
			default:
				if err == nil || release != nil {
					t.Fatal("invalid primary unexpectedly accepted")
				}
			}
		})
	}
}

func TestDevUpdaterMigration(t *testing.T) {
	const (
		dev31      = "2.0.0-dev.31"
		bridge     = "2.0.0-dev.32"
		monorepo   = "2.0.0-dev.33"
		releases   = "https://github.com/risense-ai/respire/releases"
		legacyBase = "https://github.com/risense-ai/respire-client2/releases/download/v"
		catalogURL = "https://api.github.com/repos/risense-ai/respire/releases?per_page=100&page=1"
		identity   = "Invalid component update artifact identity"
	)
	name := host.ClientAsset("windows", "amd64")
	for _, tc := range []struct {
		name             string
		current, target  string
		bridgeOnly       bool
		legacyOnly       bool
		foreign, corrupt bool
		wantCheckError   bool
	}{
		{name: "dev31-rejects-dev33-with-bridge-listed", current: dev31, target: monorepo, legacyOnly: true, wantCheckError: true},
		{name: "dev31-accepts-bridge-directly", current: dev31, target: bridge, bridgeOnly: true, legacyOnly: true},
		{name: "bridge-updates-to-dev33-with-both-listed", current: bridge, target: monorepo},
		{name: "unknown-url-fails-closed", current: dev31, target: monorepo, foreign: true, wantCheckError: true},
		{name: "legacy-layout-rejects-corruption", current: dev31, target: bridge, bridgeOnly: true, corrupt: true},
		{name: "monorepo-layout-rejects-corruption", current: bridge, target: monorepo, corrupt: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			responses := make(map[string][]byte)
			manifestURLs := make(map[string]string)
			var catalog []map[string]any
			encode := func(value any) []byte {
				t.Helper()
				data, err := json.Marshal(value)
				if err != nil {
					t.Fatal(err)
				}
				return data
			}
			for _, version := range []string{bridge, monorepo} {
				tag := "client2-v" + version
				origin := releases + "/download/" + tag + "/"
				artifactURL := origin + name
				manifestURL := origin + updateManifestAsset
				manifestURLs[version] = artifactURL
				if version == bridge {
					manifestURLs[version] = legacyBase + version + "/" + name
				} else if tc.foreign {
					manifestURLs[version] = strings.Replace(artifactURL, "/risense-ai/respire/", "/risense-ai/other/", 1)
				}
				binary := []byte("synthetic installer for " + version)
				digest := sha256.Sum256(binary)
				responses[manifestURL] = encode(updateManifest{SchemaVersion: 1, Dev: manifestRelease{
					Version: version,
					Artifacts: []manifestArtifact{{
						Filename: name, URL: manifestURLs[version], Size: int64(len(binary)),
						SHA256: base64.StdEncoding.EncodeToString(digest[:]),
					}},
				}})
				if tc.corrupt && version == tc.target {
					binary[0] ^= 1
				}
				responses[artifactURL] = binary
				if !tc.bridgeOnly || version == bridge {
					catalog = append(catalog, map[string]any{
						"tag_name": tag, "published_at": "2026-11-25T00:00:00Z", "draft": false, "prerelease": true,
						"assets": []host.ReleaseAsset{{Name: updateManifestAsset, URL: manifestURL}, {Name: name, URL: artifactURL}},
					})
				}
			}
			responses[catalogURL] = encode(catalog)
			var requests []string
			client := &http.Client{Transport: updateTransport(func(req *http.Request) (*http.Response, error) {
				address := req.URL.String()
				requests = append(requests, address)
				body, ok := responses[address]
				if !ok {
					t.Fatalf("unexpected request: %s", address)
				}
				return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(bytes.NewReader(body))}, nil
			})}
			origin := releases + "/download/client2-v" + tc.target + "/"
			wantRequests := []string{catalogURL, origin + updateManifestAsset}
			t.Cleanup(func() {
				if !slices.Equal(requests, wantRequests) {
					t.Errorf("requests = %q, want %q", requests, wantRequests)
				}
			})
			p := newReleaseProvider(client, func() host.Preferences { return host.Preferences{ClientChannel: "dev"} })
			ctx := context.Background()
			release, err := p.Check(ctx, updater.CheckRequest{CurrentVersion: tc.current, Platform: "windows", Arch: "amd64"})
			// Reproduce dev.31's legacy-only URL gate on the selected manifest before downloading.
			if tc.legacyOnly && err == nil && release != nil && manifestURLs[release.Version] != legacyBase+release.Version+"/"+name {
				release, err = nil, errors.New(identity)
			}
			if tc.wantCheckError {
				if release != nil || err == nil || !strings.HasPrefix(err.Error(), identity) {
					t.Fatalf("Check() = %+v, %v, want artifact identity rejection", release, err)
				}
				if tc.foreign && (!strings.Contains(err.Error(), "download and install") || !strings.Contains(err.Error(), releases)) {
					t.Fatalf("Check() error lacks manual recovery guidance: %v", err)
				}
				return
			}
			if err != nil || release == nil || release.Version != tc.target || release.Channel != "dev" {
				t.Fatalf("Check() = %+v, %v, want Dev release %s", release, err, tc.target)
			}
			wantRequests = append(wantRequests, origin+name)
			var out bytes.Buffer
			err = p.Download(ctx, release, &out, func(int64, int64) {})
			if tc.corrupt {
				if err == nil || !strings.Contains(err.Error(), "digest mismatch") {
					t.Fatalf("Download() error = %v, want digest mismatch", err)
				}
			} else if err != nil || out.String() != "synthetic installer for "+tc.target {
				t.Fatalf("Download() = %q, %v, want verified installer for %s", out.String(), err, tc.target)
			}
		})
	}
}
