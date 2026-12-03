package host

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
)

func TestVerifyLanListenerPID(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	port := uint64(listener.Addr().(*net.TCPAddr).Port)
	if err := verifyLanListenerPID(uint32(os.Getpid()), port); err != nil {
		t.Fatalf("current process listener rejected: %v", err)
	}
	if err := verifyLanListenerPID(^uint32(0), port); err == nil {
		t.Fatal("listener accepted for an unrelated process")
	}
	connection, err := net.Dial("tcp", listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()
	server, err := listener.Accept()
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()
	if err := verifyLanConnectionPID(uint32(os.Getpid()), connection); err != nil {
		t.Fatalf("current process connection rejected: %v", err)
	}
	if err := verifyLanConnectionPID(^uint32(0), connection); err == nil {
		t.Fatal("connection accepted for an unrelated process")
	}
}

func TestLanTokenRefusesReplacedProfile(t *testing.T) {
	m := lanTestManager(t)
	m.profile.reopen = func() (func(), error) { return nil, errProfileScope }
	m.profile.root = m.DataRoot
	m.Root = filepath.Join(m.DataRoot, "client2")
	if _, err := m.ResetLanToken(context.Background()); !errors.Is(err, errProfileScope) {
		t.Fatalf("replaced profile was not rejected: %v", err)
	}
}

func TestLanTokenRefusesUnverifiedListener(t *testing.T) {
	m := lanTestManager(t)
	lanTestWrite(t, m, "runtime/token", "local-secret")
	var authorizedRequests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			authorizedRequests.Add(1)
		}
		io.WriteString(w, `{}`)
	}))
	defer server.Close()
	m.Endpoint = server.URL
	if _, err := m.ResetLanToken(context.Background()); err == nil {
		t.Fatal("unverified listener was accepted")
	}
	if err := m.RevokeLanToken(context.Background()); err == nil {
		t.Fatal("unverified listener was accepted for revocation")
	}
	if got := authorizedRequests.Load(); got != 0 {
		t.Fatalf("unverified listener received %d authorized requests", got)
	}
}

func TestLanTokenRefusesStoppedRuntime(t *testing.T) {
	m := lanTestManager(t)
	lanTestWrite(t, m, "runtime/token", "local-secret")
	server := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {}))
	m.Endpoint = server.URL
	server.Close()
	if _, err := m.ResetLanToken(context.Background()); err == nil || err.Error() != "Runtime is not running" {
		t.Fatalf("stopped Runtime: %v", err)
	}
	if err := m.RevokeLanToken(context.Background()); err == nil || err.Error() != "Runtime is not running" {
		t.Fatalf("stopped Runtime revocation: %v", err)
	}
}

func TestLanTokenManagementUsesOnlyLocalCredential(t *testing.T) {
	m := lanTestManager(t)
	// Production verification is covered by the unverified-listener and stopped-Runtime tests.
	m.lanRuntimeVerifier = func(context.Context) error { return nil }
	lanTestWrite(t, m, "runtime/token", "local-secret\n")
	t.Setenv("RSRS_RPC_TOKEN", strings.Repeat("env-secret", 4))
	t.Setenv("HTTP_PROXY", "http://127.0.0.1:1")
	t.Setenv("ALL_PROXY", "http://127.0.0.1:1")
	const token = "rsrs_lan_01234567890123456789012345678901"
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer local-secret" || r.Header.Get("Content-Type") != "application/json" || r.Header.Get("Origin") != "" || r.Header.Get("Cookie") != "" {
			t.Error("unsafe request headers")
		}
		body, err := io.ReadAll(r.Body)
		if err != nil || string(body) != "{}" {
			t.Errorf("body: %s %v", body, err)
		}
		switch r.URL.Path {
		case "/api/runtime/lan-token/reset":
			if r.Method != http.MethodPost {
				t.Error(r.Method)
			}
			io.WriteString(w, `{"token":"`+token+`"}`)
		case "/api/runtime/lan-token":
			if r.Method != http.MethodDelete {
				t.Error(r.Method)
			}
			w.WriteHeader(http.StatusNoContent)
		default:
			t.Error(r.URL.Path)
		}
	}))
	defer server.Close()
	m.Endpoint = server.URL
	if got, err := m.ResetLanToken(context.Background()); err != nil || got != token {
		t.Fatalf("reset: %q %v", got, err)
	}
	if err := m.RevokeLanToken(context.Background()); err != nil {
		t.Fatal(err)
	}
}

func TestLanTokenErrorsRedirectAndCancellation(t *testing.T) {
	m := lanTestManager(t)
	// Production verification is covered by the unverified-listener and stopped-Runtime tests.
	m.lanRuntimeVerifier = func(context.Context) error { return nil }
	lanTestWrite(t, m, "runtime/token", "local-secret")
	for _, tc := range []struct {
		status  int
		message string
	}{{401, "401"}, {403, "403"}, {404, "404"}, {409, "RSRS_RPC_TOKEN"}, {500, "unconfirmed"}, {307, "unconfirmed"}} {
		t.Run(tc.message, func(t *testing.T) {
			requests := 0
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				requests++
				w.Header().Set("Location", "/redirect-target")
				w.WriteHeader(tc.status)
				io.WriteString(w, "private-response-must-not-leak")
			}))
			defer server.Close()
			m.Endpoint = server.URL
			_, err := m.ResetLanToken(context.Background())
			if err == nil || !strings.Contains(err.Error(), tc.message) || strings.Contains(err.Error(), "private-response") || requests != 1 {
				t.Fatalf("%v, requests %d", err, requests)
			}
		})
	}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {}))
	m.Endpoint = server.URL
	server.Close()
	if _, err := m.ResetLanToken(context.Background()); err == nil || !strings.Contains(err.Error(), "not running") {
		t.Fatalf("refused: %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := m.ResetLanToken(ctx); err == nil || !strings.Contains(err.Error(), "unconfirmed") {
		t.Fatalf("canceled: %v", err)
	}
	for _, endpoint := range []string{"http://localhost:1", "http://192.0.2.1:1", "https://127.0.0.1:1", "http://127.0.0.1:1/path", "http://user@127.0.0.1:1"} {
		m.Endpoint = endpoint
		if _, err := m.ResetLanToken(context.Background()); err == nil {
			t.Fatalf("accepted %s", endpoint)
		}
	}
}
