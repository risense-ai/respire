package desktop

import "respire-client2/internal/i18n"

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"runtime"
	"strings"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"golang.org/x/mod/semver"
	"respire-client2/internal/host"
)

const updateManifestAsset = "client-updates.json"

type manifestArtifact struct {
	Filename string `json:"filename"`
	URL      string `json:"url"`
	Size     int64  `json:"size"`
	SHA256   string `json:"sha256"`
}

type manifestRelease struct {
	Version     string             `json:"version"`
	Notes       string             `json:"notes"`
	PublishedAt string             `json:"publishedAt"`
	Artifacts   []manifestArtifact `json:"artifacts"`
	Installers  []manifestArtifact `json:"installers,omitempty"`
}

type updateManifest struct {
	SchemaVersion int             `json:"schemaVersion"`
	Stable        manifestRelease `json:"stable"`
	Dev           manifestRelease `json:"dev"`
}

type releaseProvider struct {
	client      *http.Client
	preferences func() host.Preferences
	candidates  func(string) []string
}

func newReleaseProvider(client *http.Client, preferences func() host.Preferences, candidates ...func(string) []string) releaseProvider {
	var fn func(string) []string
	if len(candidates) > 0 {
		fn = candidates[0]
	}
	return releaseProvider{client: client, preferences: preferences, candidates: fn}
}

func (p releaseProvider) downloadCandidates(source string) []string {
	if p.candidates != nil {
		if list := p.candidates(source); len(list) > 0 {
			return list
		}
	}
	return []string{source, "https://gh-proxy.com/" + source}
}

func (p releaseProvider) Name() string { return "respire" }

func (p releaseProvider) Check(ctx context.Context, req updater.CheckRequest) (*updater.Release, error) {
	channel := p.preferences().ClientChannel
	selected, err := host.PrimaryComponentRelease(ctx, p.client, "client2", channel)
	if err != nil {
		return nil, err
	}
	if selected == nil {
		return nil, nil
	}
	version := strings.TrimPrefix(selected.MetadataTag(), "v")
	if semver.Compare("v"+version, "v"+req.CurrentVersion) <= 0 {
		return nil, nil
	}
	manifestSource, err := host.ReleaseAssetURL(*selected, "respire-client2", updateManifestAsset)
	if err != nil {
		return nil, err
	}
	var document updateManifest
	var fetchErrors []error
	for _, candidate := range p.downloadCandidates(manifestSource) {
		var candidateDoc updateManifest
		err := p.fetchJSON(ctx, candidate, &candidateDoc)
		if err == nil {
			document = candidateDoc
			fetchErrors = nil
			break
		}
		fetchErrors = append(fetchErrors, fmt.Errorf("%s: %w", sourceLabel(candidate), err))
	}
	if len(fetchErrors) > 0 {
		return nil, errors.Join(fetchErrors...)
	}
	picked := document.Stable
	if selected.Prerelease {
		picked = document.Dev
	}
	if document.SchemaVersion != 1 || picked.Version != version {
		return nil, errors.New("Client2 component update manifest identity mismatch")
	}
	filename := host.ClientAsset(req.Platform, req.Arch)
	artifacts := picked.Artifacts
	installer := false
	if runtime.GOOS == "windows" || req.Platform == "windows" {
		installerName := "respire-windows-" + req.Arch + "-setup.exe"
		for _, artifact := range picked.Installers {
			if artifact.Filename == installerName {
				filename, artifacts, installer = installerName, picked.Installers, true
				break
			}
		}
	}
	boundURL, err := host.ReleaseAssetURL(*selected, "respire-client2", filename)
	if err != nil {
		return nil, err
	}
	var matches []manifestArtifact
	for _, artifact := range artifacts {
		if artifact.Filename == filename {
			matches = append(matches, artifact)
		}
	}
	maxSize := int64(256 << 20)
	if installer {
		maxSize = 512 << 20
	}
	if len(matches) != 1 || matches[0].Size <= 0 || matches[0].Size > maxSize {
		return nil, errors.New("Invalid component update artifact count or size")
	}
	artifact := matches[0]
	// Phase 1 transition accepts both monorepo (client2-v<ver>) and legacy
	// (respire-client2/v<ver>) artifact URLs in client-updates.json while
	// always downloading from the verified monorepo release asset.
	urls, err := artifactURLs(artifact, version, filename)
	if err == nil && (artifact.URL == "" || len(urls) != 2) {
		err = errors.New(i18n.Message199157d950af577d)
	}
	if err != nil {
		return nil, fmt.Errorf(i18n.Messagecaf25328f0d70fcb, err)
	}
	digest, err := base64.StdEncoding.DecodeString(artifact.SHA256)
	if err != nil || len(digest) != sha256.Size {
		return nil, errors.New("Invalid component update artifact digest")
	}
	metadata := map[string]any{"respire.component-url": boundURL}
	if installer {
		metadata["respire.update-kind"] = "windows-installer"
	}
	return &updater.Release{
		Version: version, Channel: channel, Name: "Respire " + version, Notes: picked.Notes,
		Artifact:     updater.Artifact{Filename: filename, Size: artifact.Size, Platform: req.Platform, Arch: req.Arch},
		Verification: &updater.Verification{DigestAlgo: "sha256", Digest: digest},
		Metadata:     metadata,
	}, nil
}

func isWindowsInstallerRelease(r *updater.Release) bool {
	return r != nil && r.Metadata["respire.update-kind"] == "windows-installer"
}

func (p releaseProvider) Download(ctx context.Context, r *updater.Release, dst io.Writer, progress func(int64, int64)) error {
	stored, exists := r.Metadata["respire.component-url"]
	source, ok := stored.(string)
	expectedFilename := host.ClientAsset(r.Artifact.Platform, r.Artifact.Arch)
	maxSize := int64(256 << 20)
	if isWindowsInstallerRelease(r) {
		expectedFilename = "respire-windows-" + r.Artifact.Arch + "-setup.exe"
		maxSize = 512 << 20
	}
	if !exists || !ok || r.Artifact.Filename != expectedFilename ||
		r.Verification == nil || r.Verification.DigestAlgo != "sha256" || len(r.Verification.Digest) != sha256.Size ||
		r.Artifact.Size <= 0 || r.Artifact.Size > maxSize ||
		source != "https://github.com/risense-ai/respire/releases/download/client2-v"+r.Version+"/"+r.Artifact.Filename {
		return errors.New("Invalid bound Client2 component download")
	}
	sources := p.downloadCandidates(source)
	var failures []error
	for _, candidate := range sources {
		counter := &componentDownloadWriter{remaining: r.Artifact.Size}
		hash := sha256.New()
		counter.dest = io.MultiWriter(dst, hash)
		err := p.download(ctx, candidate, r.Artifact.Size, counter, progress)
		if err == nil {
			if counter.remaining != 0 || subtle.ConstantTimeCompare(hash.Sum(nil), r.Verification.Digest) != 1 {
				return errors.New("Client2 component download size or digest mismatch")
			}
			return nil
		}
		failures = append(failures, fmt.Errorf("%s: %w", sourceLabel(candidate), err))
		// Only retry the mirror when no bytes were written into dst yet.
		if counter.remaining != r.Artifact.Size {
			return errors.Join(failures...)
		}
	}
	return errors.Join(failures...)
}

type componentDownloadWriter struct {
	dest      io.Writer
	remaining int64
}

func (w *componentDownloadWriter) Write(bytes []byte) (int, error) {
	if int64(len(bytes)) > w.remaining {
		return 0, errors.New("Client2 component download exceeds expected size")
	}
	n, err := w.dest.Write(bytes)
	w.remaining -= int64(n)
	return n, err
}
func (p releaseProvider) download(ctx context.Context, source string, limit int64, dst io.Writer, progress func(int64, int64)) error {
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, source, nil)
	if err != nil {
		return err
	}
	request.Header.Set("Accept", "application/octet-stream")
	response, err := p.client.Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d", response.StatusCode)
	}
	if response.ContentLength > limit {
		return errors.New(i18n.Message7e4b5fa10d50dc4d)
	}
	reader := io.LimitReader(response.Body, limit+1)
	buffer := make([]byte, 128<<10)
	var written int64
	for {
		n, readErr := reader.Read(buffer)
		if n > 0 {
			if _, writeErr := dst.Write(buffer[:n]); writeErr != nil {
				return writeErr
			}
			written += int64(n)
			progress(written, response.ContentLength)
		}
		if readErr != nil {
			if readErr == io.EOF {
				return nil
			}
			return readErr
		}
	}
}

func (p releaseProvider) fetchJSON(ctx context.Context, source string, value any) error {
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, source, nil)
	if err != nil {
		return err
	}
	request.Header.Set("Accept", "application/json")
	response, err := p.client.Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d", response.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(response.Body, 2<<20+1))
	if err != nil {
		return err
	}
	if len(data) > 2<<20 {
		return errors.New(i18n.Message729471fced21b0cc)
	}
	if err = json.Unmarshal(data, value); err != nil {
		return fmt.Errorf(i18n.Message27788a0b0f509925, err)
	}
	return nil
}

func artifactURLs(item manifestArtifact, releaseVersion, filename string) ([]string, error) {
	if item.Filename != filename || item.SHA256 == "" || item.Size < 0 {
		return nil, errors.New(i18n.Message199157d950af577d)
	}
	monorepoBase := "https://github.com/risense-ai/respire/releases/download/client2-v" + releaseVersion + "/" + filename
	legacyBase := "https://github.com/risense-ai/respire-client2/releases/download/v" + releaseVersion + "/" + filename
	chosen := monorepoBase
	if item.URL != "" {
		parsed, err := url.Parse(item.URL)
		if err != nil || parsed.Scheme != "https" || parsed.Host != "github.com" {
			return nil, errors.New(i18n.Message5ce7153f319d5aea)
		}
		switch item.URL {
		case monorepoBase:
			chosen = monorepoBase
		case legacyBase:
			chosen = legacyBase
		default:
			return nil, errors.New(i18n.Message71e1860911aeece1)
		}
	}
	return []string{"https://gh-proxy.com/" + chosen, chosen}, nil
}

func sourceLabel(source string) string {
	if strings.Contains(source, "gh-proxy.com") {
		return i18n.Messagee18e38d45cde0d67
	}
	return "GitHub"
}
