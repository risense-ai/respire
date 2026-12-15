package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
)

const (
	probeRangeBytes    int64 = 65536
	defaultProbeTimeout      = 5 * time.Second
	defaultIdleTimeout       = 15 * time.Second
)

type CandidateSource struct {
	ID     string
	URL    string
	Prefix string
	Origin bool
}

type ProbeResult struct {
	Source CandidateSource
	TTFB   time.Duration
	Total  time.Duration
}

type DownloadOptions struct {
	ProbeTimeout time.Duration
	IdleTimeout  time.Duration
	Progress     func(downloaded, total int64)
}

func BuildCandidates(targetURL string, mirrors []Mirror, allowInsecureLocal bool) []CandidateSource {
	var out []CandidateSource
	seen := make(map[string]struct{})
	for _, m := range mirrors {
		if m.ID == "" || m.Prefix == "" || validateEndpointURL(m.Prefix, allowInsecureLocal) != nil {
			continue
		}
		prefix := strings.TrimRight(m.Prefix, "/") + "/"
		candidateURL := prefix + targetURL
		if _, dup := seen[candidateURL]; dup {
			continue
		}
		seen[candidateURL] = struct{}{}
		out = append(out, CandidateSource{ID: m.ID, URL: candidateURL, Prefix: prefix})
	}
	if _, dup := seen[targetURL]; !dup {
		out = append(out, CandidateSource{ID: "origin", URL: targetURL, Origin: true})
	}
	return out
}

func looksLikeHTML(sample []byte) bool {
	trimmed := bytes.ToLower(bytes.TrimSpace(sample))
	return bytes.HasPrefix(trimmed, []byte("<!doctype")) ||
		bytes.HasPrefix(trimmed, []byte("<html")) ||
		bytes.HasPrefix(trimmed, []byte("<head")) ||
		bytes.HasPrefix(trimmed, []byte("<body"))
}

func isHTMLContentType(header http.Header) bool {
	ct := strings.ToLower(header.Get("Content-Type"))
	return strings.Contains(ct, "text/html") || strings.Contains(ct, "application/xhtml+xml")
}

func probeOne(ctx context.Context, client *http.Client, src CandidateSource, totalSize int64, timeout time.Duration) (ProbeResult, error) {
	probeLen := probeRangeBytes
	if totalSize < probeLen {
		probeLen = totalSize
	}
	pctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()

	req, err := http.NewRequestWithContext(pctx, http.MethodGet, src.URL, nil)
	if err != nil {
		return ProbeResult{}, err
	}
	req.Header.Set("Range", fmt.Sprintf("bytes=0-%d", probeLen-1))

	start := time.Now()
	resp, err := client.Do(req)
	if err != nil {
		return ProbeResult{}, err
	}
	defer resp.Body.Close()
	ttfb := time.Since(start)

	if resp.StatusCode != http.StatusPartialContent && resp.StatusCode != http.StatusOK {
		return ProbeResult{}, fmt.Errorf("http %d", resp.StatusCode)
	}
	if totalSize > probeLen && resp.StatusCode != http.StatusPartialContent {
		return ProbeResult{}, errors.New("range ignored on large payload")
	}
	if isHTMLContentType(resp.Header) {
		return ProbeResult{}, errors.New("html content-type")
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, probeLen+1))
	if err != nil {
		return ProbeResult{}, err
	}
	if int64(len(body)) != probeLen {
		return ProbeResult{}, fmt.Errorf("unexpected probe length %d (want %d)", len(body), probeLen)
	}
	if looksLikeHTML(body) {
		return ProbeResult{}, errors.New("html body")
	}
	return ProbeResult{Source: src, TTFB: ttfb, Total: time.Since(start)}, nil
}

func ProbeCandidates(ctx context.Context, client *http.Client, candidates []CandidateSource, totalSize int64, timeout time.Duration) []ProbeResult {
	if timeout <= 0 {
		timeout = defaultProbeTimeout
	}
	results := make([]ProbeResult, 0, len(candidates))
	var mu sync.Mutex
	var wg sync.WaitGroup
	for _, c := range candidates {
		wg.Add(1)
		go func(src CandidateSource) {
			defer wg.Done()
			res, err := probeOne(ctx, client, src, totalSize, timeout)
			if err != nil {
				return
			}
			mu.Lock()
			results = append(results, res)
			mu.Unlock()
		}(c)
	}
	wg.Wait()
	sort.Slice(results, func(i, j int) bool {
		if results[i].Total != results[j].Total {
			return results[i].Total < results[j].Total
		}
		return results[i].TTFB < results[j].TTFB
	})
	return results
}

func DownloadVerified(ctx context.Context, client *http.Client, candidates []CandidateSource, expectedSize int64, expectedSHA256Hex, destPath string, opts DownloadOptions) (CandidateSource, error) {
	expectedDigest, err := hex.DecodeString(strings.TrimSpace(expectedSHA256Hex))
	if err != nil || len(expectedDigest) != sha256.Size {
		return CandidateSource{}, errors.New("invalid expected sha256")
	}
	if opts.IdleTimeout <= 0 {
		opts.IdleTimeout = defaultIdleTimeout
	}

	ranked := ProbeCandidates(ctx, client, candidates, expectedSize, opts.ProbeTimeout)
	if len(ranked) == 0 {
		return CandidateSource{}, errors.New("no healthy download candidates")
	}
	ordered := make([]CandidateSource, 0, len(ranked))
	for _, r := range ranked {
		ordered = append(ordered, r.Source)
	}

	var errs []error
	for _, src := range ordered {
		if ctx.Err() != nil {
			return CandidateSource{}, ctx.Err()
		}
		err := downloadFromCandidate(ctx, client, src, expectedSize, destPath, opts.IdleTimeout, opts.Progress)
		if err == nil {
			if verr := verifyFileSHA256(destPath, expectedDigest); verr != nil {
				_ = os.Remove(destPath)
				errs = append(errs, fmt.Errorf("%s: %w", src.ID, verr))
				continue
			}
			return src, nil
		}
		errs = append(errs, fmt.Errorf("%s: %w", src.ID, err))
	}
	_ = os.Remove(destPath)
	return CandidateSource{}, fmt.Errorf("all download candidates failed: %w", errors.Join(errs...))
}

func downloadFromCandidate(ctx context.Context, client *http.Client, src CandidateSource, expectedSize int64, destPath string, idleTimeout time.Duration, progress func(int64, int64)) error {
	f, err := os.OpenFile(destPath, os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return err
	}
	defer f.Close()

	info, err := f.Stat()
	if err != nil {
		return err
	}
	offset := info.Size()
	if offset > expectedSize {
		if err := f.Truncate(0); err != nil {
			return err
		}
		offset = 0
	}
	if offset == expectedSize {
		return nil
	}
	if _, err := f.Seek(offset, io.SeekStart); err != nil {
		return err
	}

	reqCtx, cancelReq := context.WithCancel(ctx)
	defer cancelReq()

	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, src.URL, nil)
	if err != nil {
		return err
	}
	if offset > 0 {
		req.Header.Set("Range", fmt.Sprintf("bytes=%d-", offset))
	}

	timer := time.AfterFunc(idleTimeout, cancelReq)
	defer timer.Stop()

	resp, err := client.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK && resp.StatusCode != http.StatusPartialContent {
		return fmt.Errorf("http %d", resp.StatusCode)
	}
	if isHTMLContentType(resp.Header) {
		return errors.New("html content-type")
	}
	if offset > 0 && resp.StatusCode == http.StatusOK {
		if err := f.Truncate(0); err != nil {
			return err
		}
		if _, err := f.Seek(0, io.SeekStart); err != nil {
			return err
		}
		offset = 0
	}

	buf := make([]byte, 32*1024)
	firstChunk := offset == 0
	for {
		timer.Reset(idleTimeout)
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			chunk := buf[:n]
			if firstChunk {
				firstChunk = false
				if looksLikeHTML(chunk) {
					return errors.New("html body")
				}
			}
			if offset+int64(n) > expectedSize {
				return errors.New("download exceeds expected size")
			}
			if _, werr := f.Write(chunk); werr != nil {
				return werr
			}
			offset += int64(n)
			if progress != nil {
				progress(offset, expectedSize)
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return rerr
		}
	}
	if offset != expectedSize {
		return fmt.Errorf("incomplete download: got %d of %d bytes", offset, expectedSize)
	}
	return f.Sync()
}

func verifyFileSHA256(path string, expected []byte) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return err
	}
	if subtle.ConstantTimeCompare(h.Sum(nil), expected) != 1 {
		return errors.New("sha256 mismatch")
	}
	return nil
}
