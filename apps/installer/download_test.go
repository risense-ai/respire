package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func makeSyntheticPayload(size int) ([]byte, string) {
	buf := bytes.Repeat([]byte("RESP-PAYLOAD-0123456789ABCDEF!"), size/30+1)[:size]
	sum := sha256.Sum256(buf)
	return buf, hex.EncodeToString(sum[:])
}

func TestProbeAndDownloadFailoverAndResume(t *testing.T) {
	payload, hexSum := makeSyntheticPayload(180 * 1024)
	var stallServed atomic.Bool
	var resumeOffset atomic.Int64

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasPrefix(r.URL.Path, "/html-ct/"):
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write([]byte("<html>error</html>"))
		case strings.HasPrefix(r.URL.Path, "/html-body/"):
			w.Header().Set("Content-Type", "application/octet-stream")
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write(append([]byte("<!DOCTYPE html>"), make([]byte, 65536-15)...))
		case strings.HasPrefix(r.URL.Path, "/bad-status/"):
			w.WriteHeader(http.StatusBadGateway)
		case strings.HasPrefix(r.URL.Path, "/short/"):
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write(payload[:1024])
		case strings.HasPrefix(r.URL.Path, "/stall-then-fail/"):
			rng := r.Header.Get("Range")
			if rng == "bytes=0-65535" {
				w.WriteHeader(http.StatusPartialContent)
				_, _ = w.Write(payload[:65536])
				return
			}
			// Fast on probe, but stalls mid-stream on full download!
			if stallServed.CompareAndSwap(false, true) {
				w.WriteHeader(http.StatusOK)
				_, _ = w.Write(payload[:80*1024])
				if f, ok := w.(http.Flusher); ok {
					f.Flush()
				}
				time.Sleep(400 * time.Millisecond)
				return
			}
			w.WriteHeader(http.StatusServiceUnavailable)
		case strings.HasPrefix(r.URL.Path, "/slow-healthy/"):
			rng := r.Header.Get("Range")
			if rng == "bytes=0-65535" {
				time.Sleep(60 * time.Millisecond)
				w.WriteHeader(http.StatusPartialContent)
				_, _ = w.Write(payload[:65536])
				return
			}
			start := int64(0)
			if strings.HasPrefix(rng, "bytes=") {
				parts := strings.SplitN(strings.TrimPrefix(rng, "bytes="), "-", 2)
				if v, err := strconv.ParseInt(parts[0], 10, 64); err == nil {
					start = v
					resumeOffset.Store(v)
				}
			}
			w.Header().Set("Content-Range", fmt.Sprintf("bytes %d-%d/%d", start, len(payload)-1, len(payload)))
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write(payload[start:])
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	targetURL := srv.URL + "/origin/respire.bin"
	candidates := []CandidateSource{
		{ID: "html-ct", URL: srv.URL + "/html-ct/respire.bin"},
		{ID: "html-body", URL: srv.URL + "/html-body/respire.bin"},
		{ID: "bad-status", URL: srv.URL + "/bad-status/respire.bin"},
		{ID: "short", URL: srv.URL + "/short/respire.bin"},
		{ID: "stall-then-fail", URL: srv.URL + "/stall-then-fail/respire.bin"},
		{ID: "slow-healthy", URL: srv.URL + "/slow-healthy/respire.bin"},
	}

	dest := filepath.Join(t.TempDir(), "payload.part")
	winner, err := DownloadVerified(context.Background(), srv.Client(), candidates, int64(len(payload)), hexSum, dest, DownloadOptions{
		ProbeTimeout: 500 * time.Millisecond,
		IdleTimeout:  120 * time.Millisecond,
	})
	if err != nil {
		t.Fatalf("DownloadVerified failed: %v", err)
	}
	if winner.ID != "slow-healthy" {
		t.Fatalf("expected winning candidate slow-healthy, got %q", winner.ID)
	}
	if resumeOffset.Load() != 80*1024 {
		t.Fatalf("expected Range resume at %d bytes, got %d (targetURL=%s)", 80*1024, resumeOffset.Load(), targetURL)
	}
}

func TestDownloadCorruptPayloadFailsClosed(t *testing.T) {
	payload, _ := makeSyntheticPayload(90 * 1024)
	wrongSum := strings.Repeat("0", 64)

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Range") == "bytes=0-65535" {
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write(payload[:65536])
			return
		}
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write(payload)
	}))
	defer srv.Close()

	dest := filepath.Join(t.TempDir(), "payload.part")
	_, err := DownloadVerified(context.Background(), srv.Client(), []CandidateSource{
		{ID: "origin", URL: srv.URL + "/payload.bin", Origin: true},
	}, int64(len(payload)), wrongSum, dest, DownloadOptions{
		ProbeTimeout: time.Second,
		IdleTimeout:  time.Second,
	})
	if err == nil || !strings.Contains(err.Error(), "sha256 mismatch") {
		t.Fatalf("expected sha256 mismatch error, got: %v", err)
	}
}

func TestDownloadAllProbesRejectedNeverDownloads(t *testing.T) {
	var nonRangeRequests atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Range") == "" {
			nonRangeRequests.Add(1)
		}
		w.WriteHeader(http.StatusBadGateway)
	}))
	defer srv.Close()

	dest := filepath.Join(t.TempDir(), "payload.part")
	_, err := DownloadVerified(context.Background(), srv.Client(), []CandidateSource{
		{ID: "origin", URL: srv.URL + "/payload.bin", Origin: true},
	}, 90*1024, strings.Repeat("a", 64), dest, DownloadOptions{
		ProbeTimeout: time.Second,
		IdleTimeout:  time.Second,
	})
	if err == nil || !strings.Contains(err.Error(), "no healthy download candidates") {
		t.Fatalf("expected no healthy download candidates error, got: %v", err)
	}
	if nonRangeRequests.Load() != 0 {
		t.Fatalf("expected 0 non-Range downloads when probe failed, got %d", nonRangeRequests.Load())
	}
}

func TestAllMirrorsDownFallbackDrill(t *testing.T) {
	payload, hexSum := makeSyntheticPayload(128 * 1024)
	var originDown atomic.Bool

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasPrefix(r.URL.Path, "/m-502/"):
			w.WriteHeader(http.StatusBadGateway)
		case strings.HasPrefix(r.URL.Path, "/m-html/"):
			w.Header().Set("Content-Type", "text/html")
			w.WriteHeader(http.StatusPartialContent)
			_, _ = w.Write([]byte("<html>down</html>"))
		case strings.HasPrefix(r.URL.Path, "/m-hang/"):
			time.Sleep(400 * time.Millisecond)
		case r.URL.Path == "/origin/respire.bin":
			if originDown.Load() {
				w.WriteHeader(http.StatusServiceUnavailable)
				return
			}
			if r.Header.Get("Range") == "bytes=0-65535" {
				w.WriteHeader(http.StatusPartialContent)
				_, _ = w.Write(payload[:65536])
				return
			}
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(payload)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	targetURL := srv.URL + "/origin/respire.bin"
	mirrors := []Mirror{
		{ID: "m-502", Prefix: srv.URL + "/m-502/"},
		{ID: "m-html", Prefix: srv.URL + "/m-html/"},
		{ID: "m-hang", Prefix: srv.URL + "/m-hang/"},
	}
	candidates := BuildCandidates(targetURL, mirrors, true)

	dest := filepath.Join(t.TempDir(), "payload.part")
	winner, err := DownloadVerified(context.Background(), srv.Client(), candidates, int64(len(payload)), hexSum, dest, DownloadOptions{
		ProbeTimeout: 150 * time.Millisecond,
		IdleTimeout:  500 * time.Millisecond,
	})
	if err != nil {
		t.Fatalf("expected direct origin fallback when all mirrors down: %v", err)
	}
	if !winner.Origin || winner.ID != "origin" {
		t.Fatalf("expected origin fallback winner, got %+v", winner)
	}
	got, err := os.ReadFile(dest)
	if err != nil || !bytes.Equal(got, payload) {
		t.Fatalf("unexpected fallback payload: err=%v", err)
	}

	// Total outage (mirrors + origin down) must fail closed.
	originDown.Store(true)
	dest2 := filepath.Join(t.TempDir(), "outage.part")
	if _, err := DownloadVerified(context.Background(), srv.Client(), candidates, int64(len(payload)), hexSum, dest2, DownloadOptions{
		ProbeTimeout: 150 * time.Millisecond,
		IdleTimeout:  500 * time.Millisecond,
	}); err == nil || !strings.Contains(err.Error(), "no healthy download candidates") {
		t.Fatalf("expected fail-closed on total outage, got: %v", err)
	}
}
