package host

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/mod/semver"
	"respire-client2/internal/i18n"
)

const (
	monoReleaseRepo         = "respire"
	maxCachedCatalogEntries = 40
)

type cachedCatalogEntry struct {
	etag    string
	body    []byte
	checked time.Time
}

var componentCatalogNow = time.Now

type catalogCacheKey struct {
	client *http.Client
	url    string
}

var componentCatalogCache = struct {
	mu      sync.Mutex
	entries map[catalogCacheKey]cachedCatalogEntry
}{
	entries: make(map[catalogCacheKey]cachedCatalogEntry),
}

func resetComponentCatalogCache() {
	componentCatalogCache.mu.Lock()
	defer componentCatalogCache.mu.Unlock()
	componentCatalogCache.entries = make(map[catalogCacheKey]cachedCatalogEntry)
}

var componentVersion = regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-dev\.(0|[1-9][0-9]*))?$`)

// PrimaryComponentRelease only reports absence after successfully reading a
// complete official catalog. A chosen but incomplete release is not absence.
func PrimaryComponentRelease(ctx context.Context, client *http.Client, component, channel string) (*ReleaseInfo, error) {
	switch component {
	case "runtime", "cli", "client2":
	default:
		return nil, errors.New("invalid release component")
	}
	if channel != "stable" && channel != "dev" {
		return nil, errors.New("invalid release channel")
	}
	prefix := component + "-v"
	type catalogEntry struct {
		ReleaseInfo
		PublishedAt  string `json:"published_at"`
		IsDraft      *bool  `json:"draft"`
		IsPrerelease *bool  `json:"prerelease"`
	}
	var chosen *ReleaseInfo
	seen := make(map[string]bool)
	for page := 1; page <= 40; page++ {
		url := fmt.Sprintf("https://api.github.com/repos/risense-ai/respire/releases?per_page=100&page=%d", page)
		var entries []catalogEntry
		if err := fetchOfficialComponentCatalog(ctx, client, url, &entries); err != nil {
			return nil, err
		}
		if entries == nil || len(entries) > 100 {
			return nil, errors.New("invalid component release catalog")
		}
		for _, entry := range entries {
			if entry.Tag == "" || entry.IsDraft == nil || entry.IsPrerelease == nil {
				return nil, errors.New("incomplete release catalog entry")
			}
			entry.Draft, entry.Prerelease = *entry.IsDraft, *entry.IsPrerelease
			version, applies := strings.CutPrefix(entry.Tag, prefix)
			if !applies || entry.Draft {
				continue
			}
			match := componentVersion.FindStringSubmatch(version)
			if len(match) != 5 || match[0] != version || entry.Prerelease != (match[4] != "") ||
				entry.PublishedAt == "" || seen[entry.Tag] {
				return nil, errors.New("invalid or duplicate published component release")
			}
			for _, number := range match[1:] {
				if number == "" {
					continue
				}
				n, err := strconv.ParseUint(number, 10, 64)
				if err != nil || n > 9_007_199_254_740_991 {
					return nil, errors.New("invalid component release version number")
				}
			}
			seen[entry.Tag] = true
			if channel == "stable" && entry.Prerelease {
				continue
			}
			if chosen == nil || semver.Compare("v"+version, chosen.MetadataTag()) > 0 {
				selected := entry.ReleaseInfo
				selected.component = component
				chosen = &selected
			}
		}
		if len(entries) < 100 {
			return chosen, nil
		}
	}
	return nil, errors.New("component release catalog exceeds page limit")
}

func fetchOfficialComponentCatalog(ctx context.Context, client *http.Client, url string, out any) error {
	official := *client
	official.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return err
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "Respire-Client2")
	cacheKey := catalogCacheKey{client: client, url: url}
	componentCatalogCache.mu.Lock()
	cached, hasCached := componentCatalogCache.entries[cacheKey]
	componentCatalogCache.mu.Unlock()
	if hasCached && componentCatalogNow().Sub(cached.checked) < time.Hour {
		return json.Unmarshal(cached.body, out)
	}
	if hasCached && cached.etag != "" {
		req.Header.Set("If-None-Match", cached.etag)
	}
	response, err := official.Do(req)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode == http.StatusNotModified && hasCached {
		cached.checked = componentCatalogNow()
		componentCatalogCache.mu.Lock()
		componentCatalogCache.entries[cacheKey] = cached
		componentCatalogCache.mu.Unlock()
		return json.Unmarshal(cached.body, out)
	}
	if response.StatusCode != http.StatusOK {
		return &httpStatusError{
			code:        response.StatusCode,
			rateLimited: response.StatusCode == http.StatusForbidden && response.Header.Get("X-RateLimit-Remaining") == "0",
		}
	}
	body, err := io.ReadAll(io.LimitReader(response.Body, 2<<20+1))
	if err != nil {
		return err
	}
	if len(body) > 2<<20 {
		return errors.New("component release catalog exceeds response limit")
	}
	if err := json.Unmarshal(body, out); err != nil {
		return err
	}
	{
		componentCatalogCache.mu.Lock()
		if _, exists := componentCatalogCache.entries[cacheKey]; !exists && len(componentCatalogCache.entries) >= maxCachedCatalogEntries {
			componentCatalogCache.entries = make(map[catalogCacheKey]cachedCatalogEntry)
		}
		componentCatalogCache.entries[cacheKey] = cachedCatalogEntry{
			etag:    strings.TrimSpace(response.Header.Get("ETag")),
			body:    append([]byte(nil), body...),
			checked: componentCatalogNow(),
		}
		componentCatalogCache.mu.Unlock()
	}
	return nil
}

// MetadataTag is the legacy-neutral wire tag retained in byte-identical mirrors.
func (r ReleaseInfo) MetadataTag() string {
	if r.component != "" {
		return strings.TrimPrefix(r.Tag, r.component+"-")
	}
	return r.Tag
}

func (r ReleaseInfo) assetRepository(legacy string) (string, error) {
	if r.component == "" {
		return legacy, nil
	}
	if legacy != "respire-"+r.component {
		return "", errors.New("release does not belong to requested component")
	}
	return monoReleaseRepo, nil
}

func (m *Manager) latestComponentRelease(ctx context.Context, component, _ string, channel string) (ReleaseInfo, error) {
	primary, err := PrimaryComponentRelease(ctx, m.HTTPClient, component, channel)
	if err != nil {
		return ReleaseInfo{}, err
	}
	if primary != nil {
		return *primary, nil
	}
	if channel == "stable" && component == "runtime" {
		return ReleaseInfo{}, errors.New(i18n.Messageae1bfbbcb51146a0)
	}
	return ReleaseInfo{}, errors.New("no published release")
}

func (m *Manager) componentMetadata(ctx context.Context, release ReleaseInfo, url string, raw *json.RawMessage) error {
	key := catalogCacheKey{client: m.HTTPClient, url: url}
	componentCatalogCache.mu.Lock()
	cached, found := componentCatalogCache.entries[key]
	componentCatalogCache.mu.Unlock()
	if found && componentCatalogNow().Sub(cached.checked) < time.Hour {
		*raw = append((*raw)[:0], cached.body...)
		return nil
	}
	var err error
	if release.component != "" {
		err = m.fetchJSONOnce(ctx, url, raw)
	} else {
		err = m.fetchJSON(ctx, url, raw)
	}
	if err == nil {
		componentCatalogCache.mu.Lock()
		if _, exists := componentCatalogCache.entries[key]; !exists && len(componentCatalogCache.entries) >= maxCachedCatalogEntries {
			componentCatalogCache.entries = make(map[catalogCacheKey]cachedCatalogEntry)
		}
		componentCatalogCache.entries[key] = cachedCatalogEntry{body: append([]byte(nil), (*raw)...), checked: componentCatalogNow()}
		componentCatalogCache.mu.Unlock()
	}
	return err
}
