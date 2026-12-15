package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"
)

const (
	defaultManifestURL = "https://rsrs.rs/installer-manifest.json"
	maxManifestBytes   = 2 << 20
	maxTargetBytes     = 512 << 20
)

type Mirror struct {
	ID     string `json:"id"`
	Prefix string `json:"prefix"`
}

type Target struct {
	URL    string `json:"url"`
	SHA256 string `json:"sha256"`
	Size   int64  `json:"size"`
	Kind   string `json:"kind"`
}

type Manifest struct {
	SchemaVersion int               `json:"schemaVersion"`
	Channel       string            `json:"channel"`
	Version       string            `json:"version"`
	PublishedAt   string            `json:"publishedAt"`
	Mirrors       []Mirror          `json:"mirrors"`
	Targets       map[string]Target `json:"targets"`
}

func NewHTTPClient(allowInsecureLocal bool) *http.Client {
	return &http.Client{
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			if len(via) >= 10 {
				return errors.New("stopped after 10 redirects")
			}
			return validateEndpointURL(req.URL.String(), allowInsecureLocal)
		},
	}
}

func FetchManifest(ctx context.Context, client *http.Client, manifestURL string, allowInsecureLocal bool) (*Manifest, error) {
	if err := validateEndpointURL(manifestURL, allowInsecureLocal); err != nil {
		return nil, fmt.Errorf("invalid manifest url: %w", err)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, manifestURL, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("manifest HTTP %d", resp.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, maxManifestBytes+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > maxManifestBytes {
		return nil, errors.New("manifest exceeds size limit")
	}
	return ParseManifest(data, allowInsecureLocal)
}

func LoadManifestFile(path string, allowInsecureLocal bool) (*Manifest, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > maxManifestBytes {
		return nil, errors.New("manifest exceeds size limit")
	}
	return ParseManifest(data, allowInsecureLocal)
}

func ParseManifest(data []byte, allowInsecureLocal bool) (*Manifest, error) {
	var m Manifest
	if err := json.Unmarshal(data, &m); err != nil {
		return nil, fmt.Errorf("parse manifest: %w", err)
	}
	if m.SchemaVersion != 1 {
		return nil, fmt.Errorf("unsupported manifest schemaVersion: %d", m.SchemaVersion)
	}
	if len(m.Targets) == 0 {
		return nil, errors.New("manifest has no targets")
	}
	for key, t := range m.Targets {
		if err := validateTarget(t, allowInsecureLocal); err != nil {
			return nil, fmt.Errorf("target %q: %w", key, err)
		}
	}
	var validMirrors []Mirror
	for _, mirror := range m.Mirrors {
		if mirror.ID == "" || mirror.Prefix == "" {
			continue
		}
		if err := validateEndpointURL(mirror.Prefix, allowInsecureLocal); err != nil {
			continue
		}
		validMirrors = append(validMirrors, mirror)
	}
	m.Mirrors = validMirrors
	return &m, nil
}

func (m *Manifest) SelectTarget(osName, arch string) (Target, string, error) {
	key := osName + "-" + arch
	t, ok := m.Targets[key]
	if !ok {
		return Target{}, "", fmt.Errorf("no installer target for %s", key)
	}
	return t, key, nil
}

func validateTarget(t Target, allowInsecureLocal bool) error {
	if err := validateEndpointURL(t.URL, allowInsecureLocal); err != nil {
		return err
	}
	if t.Size <= 0 || t.Size > maxTargetBytes {
		return fmt.Errorf("invalid target size: %d", t.Size)
	}
	decoded, err := hex.DecodeString(strings.TrimSpace(t.SHA256))
	if err != nil || len(decoded) != 32 {
		return errors.New("invalid target sha256")
	}
	return nil
}

func validateEndpointURL(raw string, allowInsecureLocal bool) error {
	u, err := url.Parse(raw)
	if err != nil {
		return err
	}
	host := strings.ToLower(u.Hostname())
	if host == "" {
		return errors.New("url missing hostname")
	}
	switch u.Scheme {
	case "https":
		return nil
	case "http":
		if allowInsecureLocal && (host == "127.0.0.1" || host == "localhost" || host == "::1") {
			return nil
		}
		return errors.New("insecure http url rejected")
	default:
		return fmt.Errorf("unsupported url scheme %q", u.Scheme)
	}
}
