//go:build respire_cli_acceptance && (linux || windows || (darwin && cgo))

package host

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

// Explicit two-image acceptance: no download or fallback CLI/Runtime is allowed.
func TestRealCLIServingFullLogout(t *testing.T) {
	image := os.Getenv("RESPIRE_STAGE455_CLI_BIN")
	if image == "" {
		t.Fatal("supply the independently built CLI image")
	}
	if os.Getenv("RESPIRE_TEST_REAL_RUNTIME") == "" || os.Getenv("RESPIRE_TEST_REAL_RUNTIME_VERSION") == "" {
		t.Fatal("supply the independently built Runtime image and exact version")
	}
	m, info := realRuntimeManager(t)
	ctx := realRuntimeContext(t)
	t.Cleanup(func() { cleanupRealRuntime(t, m, info) })
	imageBytes, err := os.ReadFile(image)
	if err != nil {
		t.Fatal(err)
	}
	stable := filepath.Join(m.DataRoot, "bin", "rsrs"+binaryExtension())
	if err := os.WriteFile(stable, imageBytes, 0700); err != nil {
		t.Fatal(err)
	}
	secret, digest := disposableV4Session(t, m.DataRoot)
	health, err := m.startDetached(ctx, info)
	if err != nil {
		t.Fatal(err)
	}
	token, err := m.runtimeUnlockToken()
	if err != nil {
		t.Fatal(err)
	}
	realUnlockV2(t, ctx, m, health, health.DataDir, digest, token, secret, http.StatusOK)
	command := exec.CommandContext(ctx, stable, "--json", "logout", "--full")
	configureCommand(command)
	denyOutbound := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		t.Error("CLI attempted outbound HTTP during isolated logout")
		w.WriteHeader(http.StatusBadGateway)
	}))
	defer denyOutbound.Close()
	command.Env = append(os.Environ(), "RSRS_UPDATE_CHECK=0", "RSRS_UPDATE_HINT=0",
		"HTTP_PROXY="+denyOutbound.URL, "HTTPS_PROXY="+denyOutbound.URL, "ALL_PROXY="+denyOutbound.URL,
		"NO_PROXY=127.0.0.1,localhost,::1")
	var stdout, stderr bytes.Buffer
	command.Stdout, command.Stderr = &stdout, &stderr
	err = command.Run()
	// Observe only an owner verified against this disposable installation,
	// including on failure, so cleanup never targets the previous process ID.
	current, _, healthErr := m.Health(ctx)
	_, profile, account, scopeErr := m.startupScope()
	if healthErr == nil && scopeErr == nil && m.verifyScopedRuntimeOwner(ctx, current, info, profile, account) == nil {
		m.directRuntime = current
	}
	if err != nil {
		t.Fatalf("real CLI full logout: %v\n%s", err, stderr.Bytes())
	}
	var result struct {
		Status string `json:"status"`
	}
	if json.Unmarshal(stdout.Bytes(), &result) != nil || result.Status != "ok" {
		t.Fatalf("CLI logout result: %s", stdout.Bytes())
	}
	requireCompletedLocalLogout(t, ctx, m, info, health)
	requirePostLogoutWriteRestart(t, ctx, m, info)
}
