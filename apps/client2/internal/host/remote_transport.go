package host

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
)

func safeRemoteError(err error) string {
	if err == nil {
		return ""
	}
	var status *RuntimeHTTPError
	if errors.As(err, &status) {
		return fmt.Sprintf("Remote Runtime HTTP %d", status.Status)
	}
	if errors.Is(err, context.Canceled) {
		return "Remote Runtime request cancelled"
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return "Remote Runtime request timed out"
	}
	return "Remote Runtime request failed; check the endpoint and OS Keyring token"
}

type runtimeTransport struct {
	manager    *Manager
	base       http.RoundTripper
	endpoint   string
	generation uint64
	remote     bool
	session    context.Context
}

type sessionResponseBody struct {
	io.ReadCloser
	stop   func() bool
	cancel context.CancelFunc
}

func (b *sessionResponseBody) Close() error {
	b.stop()
	b.cancel()
	return b.ReadCloser.Close()
}

func (t runtimeTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	m := t.manager
	m.mu.Lock()
	current := m.sessionGeneration == t.generation && m.Endpoint == t.endpoint
	m.mu.Unlock()
	if !current {
		return nil, errors.New("Runtime session changed")
	}
	ctx, cancel := context.WithCancel(req.Context())
	stop := context.AfterFunc(t.session, cancel)
	req = req.Clone(ctx)
	origin := url.URL{Scheme: req.URL.Scheme, Host: req.URL.Host}
	if origin.String() != t.endpoint {
		stop()
		cancel()
		return nil, errors.New("Runtime request endpoint mismatch")
	}
	if t.remote {
		if err := m.authorizeRemote(ctx, req); err != nil {
			stop()
			cancel()
			return nil, err
		}
	}
	response, err := t.base.RoundTrip(req)
	if err != nil {
		stop()
		cancel()
		return nil, err
	}
	if t.remote && (response.StatusCode == http.StatusUnauthorized || response.StatusCode >= 300 && response.StatusCode < 400) {
		response.Body.Close()
		stop()
		cancel()
		return nil, &RuntimeHTTPError{Status: response.StatusCode, Detail: "Remote Runtime rejected the request"}
	}
	response.Body = &sessionResponseBody{response.Body, stop, cancel}
	return response, nil
}

func (m *Manager) runtimeHTTPClient() *http.Client {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.sessionContext == nil {
		m.sessionContext, m.sessionCancel = context.WithCancel(context.Background())
	}
	client := http.Client{}
	if m.localClient != nil {
		client = *m.localClient
	}
	base := client.Transport
	if base == nil {
		base = &http.Transport{Proxy: nil}
	}
	if transport, ok := base.(*http.Transport); ok && transport.Proxy != nil {
		copy := transport.Clone()
		copy.Proxy = nil
		base = copy
	}
	client.Jar = nil
	client.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	client.Transport = runtimeTransport{m, base, m.Endpoint, m.sessionGeneration, m.runtimeMode == "remote", m.sessionContext}
	return &client
}

func (m *Manager) authorizeRemote(ctx context.Context, req *http.Request) error {
	origin := url.URL{Scheme: req.URL.Scheme, Host: req.URL.Host}
	endpoint := origin.String()
	if endpoint != m.ActiveEndpoint() {
		return errors.New("remote Runtime session changed")
	}
	token, err := m.readRemoteToken(ctx, endpoint)
	if err != nil {
		return err
	}
	if token == nil || !validRemoteToken(*token) {
		return errors.New("remote Runtime token is missing or invalid for this endpoint")
	}
	req.Header.Del("Origin")
	req.Header.Del("Cookie")
	req.Header.Set("Authorization", "Bearer "+*token)
	return nil
}

func validRemoteToken(token string) bool {
	return token != "" && !strings.ContainsFunc(token, func(r rune) bool { return r <= 32 || r == 127 || r == ',' })
}

func (m *Manager) runtimeSessionContext() (context.Context, context.CancelFunc) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.runtimeSessionContextLocked()
}

func (m *Manager) runtimeSessionContextLocked() (context.Context, context.CancelFunc) {
	if m.sessionContext == nil {
		m.sessionContext, m.sessionCancel = context.WithCancel(context.Background())
	}
	ctx, cancel := context.WithCancel(m.sessionContext)
	return ctx, cancel
}
