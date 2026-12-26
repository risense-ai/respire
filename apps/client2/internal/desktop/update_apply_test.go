package desktop

import (
	"context"
	"crypto/sha256"
	"errors"
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

type fixtureUpdateHost struct{}

func (fixtureUpdateHost) Emit(string, ...any) bool                              { return true }
func (fixtureUpdateHost) OnEvent(string, func(any)) func()                      { return func() {} }
func (fixtureUpdateHost) OpenWindow(updater.WindowOptions) updater.WindowHandle { return nil }
func (fixtureUpdateHost) Quit()                                                 {}

type fixtureUpdateProvider struct{ attempts int }

func (*fixtureUpdateProvider) Name() string { return "fixture" }
func (*fixtureUpdateProvider) Check(context.Context, updater.CheckRequest) (*updater.Release, error) {
	digest := sha256.Sum256([]byte("synthetic update bytes"))
	return &updater.Release{Version: "3.0.0", Artifact: updater.Artifact{Filename: "fixture.exe"},
		Verification: &updater.Verification{DigestAlgo: "sha256", Digest: digest[:]}}, nil
}
func (p *fixtureUpdateProvider) Download(_ context.Context, _ *updater.Release, out io.Writer, _ func(int64, int64)) error {
	p.attempts++
	if p.attempts == 1 {
		return errors.New("synthetic interrupted download")
	}
	_, err := io.WriteString(out, "synthetic update bytes")
	return err
}

type fixtureComponentInstaller struct {
	busy                   bool
	runtimeCalls, cliCalls int
}

func (m *fixtureComponentInstaller) InstallRuntime(bool, bool) error  { m.runtimeCalls++; return nil }
func (m *fixtureComponentInstaller) InstallCLI(context.Context) error { m.cliCalls++; return nil }
func (m *fixtureComponentInstaller) RuntimeIsCurrent(context.Context, host.InstalledRuntime) (bool, error) {
	return !m.busy, nil
}

func TestStageUpdatesSkipsCurrentRuntime(t *testing.T) {
	components := &fixtureComponentInstaller{}
	pending, err := stageUpdates(t.Context(), components, nil, host.InstalledRuntime{Version: "3.0.0"}, false)
	if err != nil || pending || components.runtimeCalls != 0 || components.cliCalls != 1 {
		t.Fatalf("pending=%v components=%+v err=%v", pending, components, err)
	}
}

func TestUnifiedApplyRetriesRealUpdaterDownloadAfterError(t *testing.T) {
	// Wails stages beside its resolved executable. Redirect that target into
	// this test's directory without invoking a swap helper or restarting.
	executable, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(t.TempDir(), "fixture-app")
	if err := os.WriteFile(target, []byte("old synthetic image"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("APPDIR", filepath.Dir(executable))
	t.Setenv("APPIMAGE", target)
	provider := &fixtureUpdateProvider{}
	client := updater.New(fixtureUpdateHost{})
	if err := client.Init(updater.Config{CurrentVersion: "1.0.0", Providers: []updater.Provider{provider}, Window: updater.WindowNone}); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	components := &fixtureComponentInstaller{}
	u := &updateChecks{snapshot: updateSnapshot{Available: true}}
	apply := func(ctx context.Context) (bool, error) {
		pending, err := stageUpdates(ctx, components, client, host.InstalledRuntime{Version: "3.0.0"}, true)
		return pending || client.State() == updater.StateReady, err
	}
	if err := u.apply(t.Context(), apply); err == nil || client.State() != updater.StateError {
		t.Fatalf("first download=%s / %v", client.State(), err)
	}
	if snapshot := u.current(); !snapshot.Available || snapshot.Updating || snapshot.Error == "" {
		t.Fatalf("failed apply=%+v", snapshot)
	}
	if err := u.apply(t.Context(), apply); err != nil {
		t.Fatal(err)
	}
	if provider.attempts != 2 || client.State() != updater.StateReady || !u.current().Available || u.current().Error != "" {
		t.Fatalf("retry: attempts=%d state=%s snapshot=%+v", provider.attempts, client.State(), u.current())
	}
	staged, err := filepath.Glob(filepath.Join(filepath.Dir(target), "wails-update-*", "fixture.exe"))
	if err != nil || len(staged) != 1 {
		t.Fatalf("staged files=%v / %v", staged, err)
	}
	bytes, err := os.ReadFile(staged[0])
	if err != nil || string(bytes) != "synthetic update bytes" {
		t.Fatalf("staged payload=%q / %v", bytes, err)
	}
}

func TestUnifiedApplyKeepsDeferredRuntimePendingWithinHour(t *testing.T) {
	now := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	u := &updateChecks{now: func() time.Time { return now }, checked: now, snapshot: updateSnapshot{Available: true}}
	components := &fixtureComponentInstaller{busy: true}
	client := updater.New(fixtureUpdateHost{})
	apply := func(ctx context.Context) (bool, error) {
		return stageUpdates(ctx, components, client, host.InstalledRuntime{Version: "3.0.0"}, false)
	}
	if err := u.apply(t.Context(), apply); err != nil {
		t.Fatal(err)
	}
	if !u.current().Available {
		t.Fatal("deferred Runtime disappeared from pending updates")
	}
	components.busy = false
	now = now.Add(time.Minute)
	if _, err := u.check(t.Context(), func(context.Context) updateSnapshot {
		t.Fatal("retry must not check upstream")
		return updateSnapshot{}
	}); err != nil {
		t.Fatal(err)
	}
	if err := u.apply(t.Context(), apply); err != nil {
		t.Fatal(err)
	}
	if u.current().Available || components.runtimeCalls != 1 || components.cliCalls != 2 {
		t.Fatalf("idle apply=%+v / %+v", u.current(), components)
	}
}

func TestUnifiedApplyWaitsForCompleteCheckAndPreservesInstallation(t *testing.T) {
	u := &updateChecks{}
	started, release, checked := make(chan struct{}), make(chan struct{}), make(chan struct{})
	go func() {
		defer close(checked)
		_, _ = u.check(context.Background(), func(context.Context) updateSnapshot {
			close(started)
			<-release
			return updateSnapshot{Latest: "3.0.0", Available: true}
		})
	}()
	<-started
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := u.apply(ctx, func(context.Context) (bool, error) { t.Error("apply overlapped check"); return false, nil }); err != context.Canceled {
		t.Errorf("wait error=%v", err)
	}
	close(release)
	<-checked
	installed, finish, done := make(chan struct{}), make(chan struct{}), make(chan error, 1)
	go func() {
		done <- u.apply(t.Context(), func(context.Context) (bool, error) {
			close(installed)
			<-finish
			return true, errors.New("install failure")
		})
	}()
	<-installed
	snapshot, err := u.check(t.Context(), func(context.Context) updateSnapshot {
		t.Error("check overlapped installation")
		return updateSnapshot{}
	})
	if err != nil || !snapshot.Updating || snapshot.Latest != "3.0.0" {
		t.Errorf("installing snapshot=%+v / %v", snapshot, err)
	}
	close(finish)
	if err := <-done; err == nil {
		t.Error("installation error disappeared")
	}
	if got := u.current(); got.Updating || !got.Available || got.Error != "install failure" || got.Latest != "3.0.0" {
		t.Fatalf("completion=%+v", got)
	}
}

func TestRefreshClientRejectsStagedUpdateAfterChannelSwitch(t *testing.T) {
	d := newTelemetryDesktop(t)
	executable, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(t.TempDir(), "fixture-app")
	if err := os.WriteFile(target, []byte("old synthetic image"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("APPDIR", filepath.Dir(executable))
	t.Setenv("APPIMAGE", target)
	client := updater.New(fixtureUpdateHost{})
	provider := &fixtureUpdateProvider{attempts: 1}
	if err := client.Init(updater.Config{CurrentVersion: "1.0.0", Providers: []updater.Provider{provider}, Window: updater.WindowNone}); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	if err := client.DownloadAndInstall(t.Context()); err != nil || client.State() != updater.StateReady {
		t.Fatalf("staging: state=%s err=%v", client.State(), err)
	}
	d.app = &application.App{Updater: client}
	d.clientVersion, d.clientSource = "3.0.0", "stable"
	if err := d.refreshClient(t.Context()); err != nil {
		t.Fatalf("same-channel staged update: %v", err)
	}
	p := d.m.Preferences()
	p.ClientChannel = "dev"
	if err := d.m.SavePreferences(p); err != nil {
		t.Fatal(err)
	}
	if err := d.refreshClient(t.Context()); err == nil || err.Error() != "staged update belongs to a different channel" {
		t.Fatalf("wrong-channel staged update: %v", err)
	}
	p.ClientChannel = "stable"
	if err := d.m.SavePreferences(p); err != nil {
		t.Fatal(err)
	}
	p.ClientChannel = "dev"
	if err := d.savePreferences(p); err != nil {
		t.Fatal(err)
	}
	if err := d.refreshClient(t.Context()); err == nil || err.Error() != "staged update belongs to a different channel" {
		t.Fatalf("cleared metadata relabeled the staged binary: %v", err)
	}
	// A stable snapshot and staged client cannot authorize a dev installation.
	d.updates.snapshot = updateSnapshot{Available: true, Latest: "stable"}
	if err := d.applyUpdates(t.Context()); err == nil || err.Error() != "check for updates before applying" {
		t.Fatalf("dev apply used stable state: %v", err)
	}
	if d.restarting || client.State() != updater.StateReady || !d.updates.current("stable").Available {
		t.Fatal("wrong-channel apply restarted the client or changed stable state")
	}
}
