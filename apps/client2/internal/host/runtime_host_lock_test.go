package host

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestNewWiresProductionHostAuthority(t *testing.T) {
	m := standaloneTestManager(t)
	if m.hostAuthority == nil {
		t.Fatal("New() left hostAuthority nil")
	}
	if _, ok := m.hostAuthority.(*runtimeHostLockAuthority); !ok {
		t.Fatalf("New() wired unexpected hostAuthority type %T", m.hostAuthority)
	}
	if !m.usesStartupControl() {
		t.Fatal("New() must continue preferring startupControl for startup/unlock")
	}
	m.hostAuthority = &hostAuthorityFixture{}
	if m.usesStartupControl() {
		t.Fatal("custom test hostAuthority must bypass startupControl")
	}
}

func TestRuntimeHostLockRealBinary(t *testing.T) {
	binary := os.Getenv("RESPIRE_TEST_RUNTIME_BIN")
	if binary == "" {
		t.Skip("set RESPIRE_TEST_RUNTIME_BIN to a built rsrs-runtime binary to run real host lock tests")
	}
	m := standaloneTestManager(t)
	raw, err := os.ReadFile(binary)
	if err != nil {
		t.Fatal(err)
	}
	target, err := runtimeTarget()
	if err != nil {
		t.Fatal(err)
	}
	tree := t.TempDir()
	buildRuntimeTree(t, tree, target)
	for _, name := range []string{"rsrs-runtime-" + target, runtimeBinary()} {
		if err := os.WriteFile(filepath.Join(tree, name), raw, 0700); err != nil {
			t.Fatal(err)
		}
	}
	sum := sha256.Sum256(raw)
	hash := hex.EncodeToString(sum[:])
	version := "2.0.5-test"
	meta := RuntimeMetadata{
		Schema: 2, RuntimeVersion: version, Tag: "v" + version, Target: target,
		ArchiveFile: runtimeArchive(target), ArchiveHash: strings.Repeat("0", 64),
		Binary: "rsrs-runtime-" + target + binaryExtension(), BinaryHash: hash,
		Compat: Compat{MinCLI: "0.4.0", MaxCLI: "*"},
	}
	proof, err := fixtureReleaseJSON(t, tree, meta)
	if err != nil {
		t.Fatal(err)
	}
	meta, err = NormalizeRuntimeMetadata(proof)
	if err != nil {
		t.Fatal(err)
	}
	receipt, err := runtimeReceipt(meta)
	if err != nil {
		t.Fatal(err)
	}
	if err := m.publishRuntime(meta, func(stage string) error { return copyReleaseTree(tree, stage, receipt) }, false); err != nil {
		t.Fatal(err)
	}
	info := InstalledRuntime{Version: version, SHA256: hash}
	if err := m.selectRuntime(info); err != nil {
		t.Fatal(err)
	}
	if err := m.verifyRuntimeSelection(info); err != nil {
		t.Fatal(err)
	}

	// 1. Takeover lock survives cancellation of acquisition context and excludes peers.
	acqCtx, cancelAcq := context.WithTimeout(t.Context(), 10*time.Second)
	lock, err := m.lockRuntimeTakeover(acqCtx)
	if err != nil {
		cancelAcq()
		t.Fatalf("lockRuntimeTakeover failed: %v", err)
	}
	cancelAcq()

	busyCtx, cancelBusy := context.WithTimeout(t.Context(), 1200*time.Millisecond)
	_, busyErr := m.lockRuntimeTakeover(busyCtx)
	cancelBusy()
	if busyErr == nil {
		t.Fatal("expected competing takeover lock to fail while held after acquisition context cancellation")
	}
	if errors.Is(busyErr, errRuntimeHostAuthorityUnavailable) {
		t.Fatalf("got errRuntimeHostAuthorityUnavailable with production hostAuthority: %v", busyErr)
	}

	// 1b. Cancelling ctx while waiting behind a held takeover lock exits cleanly without racing.
	waitCtx, cancelWait := context.WithTimeout(t.Context(), 150*time.Millisecond)
	_, waitErr := m.lockRuntimeTakeover(waitCtx)
	cancelWait()
	if waitErr == nil {
		t.Fatal("expected takeover acquisition cancelled while waiting to fail")
	}

	if err := lock.Close(); err != nil {
		t.Fatalf("takeover lock Close failed: %v", err)
	}
	if err := lock.Close(); err != nil {
		t.Fatalf("idempotent takeover lock Close failed: %v", err)
	}

	nextCtx, cancelNext := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancelNext()
	next, err := m.lockRuntimeTakeover(nextCtx)
	if err != nil {
		t.Fatalf("re-acquiring takeover lock after Close failed: %v", err)
	}
	if err := next.Close(); err != nil {
		t.Fatalf("re-acquired takeover lock Close failed: %v", err)
	}

	// 2. Directory lock excludes peers and releases cleanly.
	dirCtx, cancelDir := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancelDir()
	dirLock, err := m.lockRuntimeDirectory(dirCtx, m.DataRoot)
	if err != nil {
		t.Fatalf("lockRuntimeDirectory failed: %v", err)
	}
	if _, err := m.lockRuntimeDirectory(dirCtx, m.DataRoot); err == nil {
		t.Fatal("expected competing directory lock to fail")
	}
	if err := dirLock.Close(); err != nil {
		t.Fatalf("directory lock Close failed: %v", err)
	}
	dirAgain, err := m.lockRuntimeDirectory(dirCtx, m.DataRoot)
	if err != nil {
		t.Fatalf("re-acquiring directory lock after Close failed: %v", err)
	}
	if err := dirAgain.Close(); err != nil {
		t.Fatalf("re-acquired directory lock Close failed: %v", err)
	}

	// 3. Real end-to-end desktopRuntimeAccountLogin traverses takeover lock,
	//    directory locks, maintenance publication, and --host-control-internal
	//    all the way to the auth HTTP server, then releases the takeover lock.
	var authHits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		authHits.Add(1)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusUnauthorized)
		_, _ = w.Write([]byte(`{"error":"invalid credentials"}`))
	}))
	defer srv.Close()

	m.ClientVersion = "2.1.2-test"
	opID := "desktop-25bf4cf1-9865-47fa-bf59-5147307883f9"
	m.mu.Lock()
	if m.jobs == nil {
		m.jobs = make(map[string]*Operation)
	}
	m.jobs[opID] = &Operation{ID: opID, State: "running"}
	m.mu.Unlock()

	loginCtx, cancelLogin := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancelLogin()
	_, loginErr := m.desktopRuntimeAccountLogin(
		loginCtx,
		[]string{"--addr=" + srv.URL, "--user=test-user"},
		`{"password":"test-password"}`,
		opID,
		"auth.login",
	)
	if loginErr != nil && strings.Contains(loginErr.Error(), errRuntimeHostAuthorityUnavailable.Error()) {
		t.Fatalf("desktopRuntimeAccountLogin still returned unavailable host authority: %v", loginErr)
	}
	if authHits.Load() < 1 {
		t.Fatalf("expected desktopRuntimeAccountLogin to reach auth server stub at least once, got %d hits (err=%v)", authHits.Load(), loginErr)
	}
	verifyCtx, cancelVerify := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancelVerify()
	afterLogin, err := m.lockRuntimeTakeover(verifyCtx)
	if err != nil {
		t.Fatalf("takeover lock was not released after desktopRuntimeAccountLogin: %v", err)
	}
	if err := afterLogin.Close(); err != nil {
		t.Fatalf("closing post-login takeover lock failed: %v", err)
	}
}
