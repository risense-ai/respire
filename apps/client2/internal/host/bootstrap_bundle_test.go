package host

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

func TestBootstrapBundlePromotion(t *testing.T) {
	t.Run("absent payload is a no-op", func(t *testing.T) {
		t.Setenv(bootstrapEnvOverride, filepath.Join(t.TempDir(), "missing"))
		m := newInstallTestManager(t)
		got, err := m.EnsureEmbeddedBootstrap(context.Background())
		if err != nil || got.Found || got.CLIPromoted || got.RuntimePromoted {
			t.Fatalf("unexpected result for absent payload: %+v err=%v", got, err)
		}
	})

	t.Run("fresh install promotes embedded CLI and Runtime", func(t *testing.T) {
		buildPayload(t, "1.2.3")
		stubCLIProbe(t, cliProbeFixture{tmpVersion: "1.2.3", destAbsent: true})
		m := newInstallTestManager(t)
		got, err := m.EnsureEmbeddedBootstrap(context.Background())
		if err != nil {
			t.Fatalf("EnsureEmbeddedBootstrap failed: %v", err)
		}
		if !got.Found || !got.CLIPromoted || !got.RuntimePromoted {
			t.Fatalf("expected both components promoted: %+v", got)
		}
		sel, err := m.Installed()
		if err != nil || sel.Version != "1.0.21" {
			t.Fatalf("expected bundled runtime 1.0.21 selected, got %+v err=%v", sel, err)
		}
	})

	t.Run("upgrades older installed Runtime from newer bundle", func(t *testing.T) {
		buildPayload(t, "1.2.3")
		stubCLIProbe(t, cliProbeFixture{tmpVersion: "1.2.3", destAbsent: true})
		m := newInstallTestManager(t)
		older := InstalledRuntime{Version: "0.9.0", SHA256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
		if err := os.MkdirAll(filepath.Dir(m.runtimeManifest()), 0700); err != nil {
			t.Fatal(err)
		}
		if err := writeJSON(m.runtimeManifest(), older); err != nil {
			t.Fatal(err)
		}
		got, err := m.EnsureEmbeddedBootstrap(context.Background())
		if err != nil {
			t.Fatalf("upgrade failed: %v", err)
		}
		if !got.RuntimePromoted || got.KeptNewerRuntime {
			t.Fatalf("expected older runtime upgraded: %+v", got)
		}
		sel, err := m.Installed()
		if err != nil || sel.Version != "1.0.21" {
			t.Fatalf("expected 1.0.21 selected after upgrade, got %+v err=%v", sel, err)
		}
	})

	t.Run("preserves higher hot-updated Runtime and CLI over older bundle", func(t *testing.T) {
		payloadDir := buildPayload(t, "1.2.3")
		payload, err := readBootstrapPayload()
		if err != nil {
			t.Fatal(err)
		}
		stubCLIProbe(t, cliProbeFixture{tmpVersion: "1.2.3", destVer: "2.5.0"})
		m := newInstallTestManager(t)
		cliDest := filepath.Join(m.DataRoot, "bin", cliBinary())
		if err := os.MkdirAll(filepath.Dir(cliDest), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(cliDest, []byte("existing-newer-cli"), 0700); err != nil {
			t.Fatal(err)
		}
		newer := InstalledRuntime{Version: "2.9.9", SHA256: payload.Metadata.BinaryHash}
		if err := os.MkdirAll(m.runtimeDir(newer.Version), 0700); err != nil {
			t.Fatal(err)
		}
		if err := copyTree(filepath.Join(payloadDir, bootstrapRuntimeDir), m.runtimeDir(newer.Version)); err != nil {
			t.Fatal(err)
		}
		if err := writeJSON(m.runtimeManifest(), newer); err != nil {
			t.Fatal(err)
		}

		got, err := m.EnsureEmbeddedBootstrap(context.Background())
		if err != nil {
			t.Fatalf("expected preservation without error, got %v", err)
		}
		if got.CLIPromoted || got.RuntimePromoted || !got.KeptNewerRuntime {
			t.Fatalf("expected newer hot-updated components preserved: %+v", got)
		}
		sel, err := m.Installed()
		if err != nil || sel.Version != "2.9.9" {
			t.Fatalf("expected 2.9.9 preserved, got %+v err=%v", sel, err)
		}
	})
}
