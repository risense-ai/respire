package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

func TestUnifiedUpdatesHourlyThrottle(t *testing.T) {
	for _, failed := range []bool{false, true} {
		for _, manualRefresh := range []bool{false, true} {
			t.Run(fmt.Sprintf("failed=%t/manualRefresh=%t", failed, manualRefresh), func(t *testing.T) {
				now := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
				requests := 0
				upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
					requests++
					if failed {
						w.WriteHeader(http.StatusServiceUnavailable)
					}
					fmt.Fprint(w, "fixture")
				}))
				defer upstream.Close()
				d := &desktop{updates: updateChecks{now: func() time.Time { return now }}}
				d.updates.fetch = func(ctx context.Context) updateSnapshot {
					req, err := http.NewRequestWithContext(ctx, http.MethodGet, upstream.URL, nil)
					if err != nil {
						t.Fatal(err)
					}
					res, err := upstream.Client().Do(req)
					if err != nil {
						t.Fatal(err)
					}
					defer res.Body.Close()
					snapshot := updateSnapshot{Latest: fmt.Sprintf("fixture-%d", requests)}
					if res.StatusCode != http.StatusOK {
						snapshot.Error = "unavailable"
					}
					return snapshot
				}
				handler := d.handler(http.NotFoundHandler())
				manual := func() updateSnapshot {
					req := httptest.NewRequest(http.MethodPost, "/api/updates/check", strings.NewReader("{}"))
					req.Header.Set("Content-Type", "application/json")
					req.Header.Set("X-Respire-Client", "1")
					w := httptest.NewRecorder()
					handler.ServeHTTP(w, req)
					var response struct {
						OK     bool           `json:"ok"`
						Result updateSnapshot `json:"result"`
					}
					if err := json.Unmarshal(w.Body.Bytes(), &response); err != nil || !response.OK || w.Code != 200 {
						t.Fatalf("manual check: %d %s / %v", w.Code, w.Body, err)
					}
					return response.Result
				}
				first := manual()
				now = now.Add(59*time.Minute + 59*time.Second)
				if got := manual(); got != first {
					t.Fatalf("cache changed: %+v / %+v", got, first)
				}
				// This is also the check entry used by each background polling tick.
				if got, err := d.checkUpdates(context.Background()); err != nil || got != first {
					t.Fatalf("background cache: %+v / %v", got, err)
				}
				if err := d.checkClient(false); err != nil {
					t.Fatal(err)
				}
				if requests != 1 {
					t.Fatalf("59m59s: upstream calls=%d, want 1", requests)
				}
				now = now.Add(time.Second)
				refresh := d.checkUpdates
				if manualRefresh {
					refresh = func(context.Context) (updateSnapshot, error) { return manual(), nil }
				}
				second, err := refresh(context.Background())
				if err != nil || second == first || requests != 2 {
					t.Fatalf("60m: snapshot=%+v calls=%d err=%v", second, requests, err)
				}
				if got := manual(); got != second || requests != 2 {
					t.Fatalf("manual did not share refreshed cache: %+v / %d", got, requests)
				}
				now = now.Add(61 * time.Minute)
				manual()
				if requests != 3 {
					t.Fatalf(">60m: upstream calls=%d, want 3", requests)
				}
			})
		}
	}
}

func TestUpdateChecksPerChannelIsolationAndHourlyThrottle(t *testing.T) {
	d := newTelemetryDesktop(t)
	d.m.ClientVersion = "2.1.2-dev.2"
	now := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	d.updates.now = func() time.Time { return now }
	calls := map[string]int{}
	d.updates.fetch = func(context.Context) updateSnapshot {
		channel := d.activeUpdateChannel()
		calls[channel]++
		return updateSnapshot{Latest: channel, Available: channel == "dev"}
	}
	check := func(channel string) {
		t.Helper()
		p := d.m.Preferences()
		p.ClientChannel, p.RuntimeChannel = channel, channel
		if err := d.m.SavePreferences(p); err != nil {
			t.Fatal(err)
		}
		got, err := d.checkUpdates(t.Context())
		if err != nil || got.Latest != channel {
			t.Fatalf("%s check: %+v / %v", channel, got, err)
		}
		if cached := d.updates.current(channel); cached != got {
			t.Fatalf("%s current: %+v, want %+v", channel, cached, got)
		}
	}
	check("stable")
	check("dev")
	now = now.Add(59*time.Minute + 59*time.Second)
	check("stable")
	check("dev")
	if calls["stable"] != 1 || calls["dev"] != 1 {
		t.Fatalf("59m59s upstream calls: %v, want one per channel", calls)
	}
	for _, channel := range []string{"", "unknown"} {
		got, err := d.updates.check(t.Context(), func(context.Context) updateSnapshot {
			t.Fatal("default stable cache refetched")
			return updateSnapshot{}
		}, channel)
		if err != nil || got.Latest != "stable" || d.updates.current(channel) != got {
			t.Fatalf("default %q: %+v / %v", channel, got, err)
		}
	}
	now = now.Add(time.Second)
	check("dev")
	if calls["stable"] != 1 || calls["dev"] != 2 {
		t.Fatalf("60m dev refresh altered stable: %v", calls)
	}
	check("stable")
	if calls["stable"] != 2 || calls["dev"] != 2 {
		t.Fatalf("60m upstream calls: %v", calls)
	}
}

func TestPatchPreferencesUnifiesSingleChannel(t *testing.T) {
	base := newTelemetryDesktop(t).m.Preferences()
	for _, body := range []string{`{"clientChannel":"dev"}`, `{"runtimeChannel":"dev"}`} {
		for _, channel := range []string{"stable", "dev"} {
			base.ClientChannel, base.RuntimeChannel = "stable", "stable"
			body := strings.ReplaceAll(body, "dev", channel)
			got, err := patchPreferences(base, []byte(body))
			if err != nil || got.ClientChannel != channel || got.RuntimeChannel != channel {
				t.Fatalf("patch %s: %+v / %v", body, got, err)
			}
		}
	}
}

func TestSavePreferencesClearsClientUpdateOnChannelChange(t *testing.T) {
	d := newTelemetryDesktop(t)
	for _, channel := range []string{"dev", "stable"} {
		d.clientVersion, d.clientNotes, d.clientError = "old", "old notes", "old error"
		ctx, cancel := context.WithCancel(t.Context())
		d.updateCancel = cancel
		p := d.m.Preferences()
		p.ClientChannel = channel
		if err := d.savePreferences(p); err != nil {
			cancel()
			t.Fatal(err)
		}
		if ctx.Err() != context.Canceled {
			t.Error("channel switch did not cancel the in-flight update")
		}
		cancel()
		if d.clientVersion != "" || d.clientNotes != "" || d.clientError != "" || d.clientSource != channel {
			t.Fatalf("%s kept stale client state: %q %q %q %q", channel, d.clientVersion, d.clientNotes, d.clientError, d.clientSource)
		}
	}
}

func TestUnifiedUpdateCanceledFetchPreservesCache(t *testing.T) {
	previous := updateSnapshot{Latest: "previous"}
	checked := time.Now().Add(-2 * minUpdateCheckInterval)
	u := updateChecks{snapshot: previous, checked: checked}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	_, err := u.check(ctx, func(context.Context) updateSnapshot {
		cancel()
		return updateSnapshot{Error: "interrupted"}
	})
	if err != context.Canceled || u.snapshot != previous || u.checked != checked || u.running != nil {
		t.Fatalf("after cancellation: snapshot=%+v checked=%v running=%v err=%v", u.snapshot, u.checked, u.running, err)
	}
	got, err := u.check(context.Background(), func(context.Context) updateSnapshot {
		return updateSnapshot{Latest: "fresh"}
	})
	if err != nil || got.Latest != "fresh" {
		t.Fatalf("immediate retry: %+v / %v", got, err)
	}
}

func TestUnifiedUpdateCheckCoalescesAndCancelsWaiter(t *testing.T) {
	u := &updateChecks{}
	started, release, done := make(chan struct{}), make(chan struct{}), make(chan struct{})
	fetch := func(context.Context) updateSnapshot {
		close(started)
		<-release
		return updateSnapshot{Latest: "one"}
	}
	go func() { defer close(done); _, _ = u.check(context.Background(), fetch) }()
	<-started
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := u.check(ctx, fetch); err != context.Canceled {
		t.Errorf("waiter error=%v", err)
	}
	close(release)
	<-done
	if got, err := u.check(context.Background(), func(context.Context) updateSnapshot {
		t.Error("cached owner result refetched upstream")
		return updateSnapshot{}
	}); err != nil || got.Latest != "one" {
		t.Fatalf("cached owner result=%+v / %v", got, err)
	}
}

func TestUpdateApplyUsesActiveChannelAndCancelsOnSwitch(t *testing.T) {
	u := &updateChecks{}
	stable := updateSnapshot{Latest: "stable", Available: true}
	dev := updateSnapshot{Latest: "dev", Available: true, runtime: host.InstalledRuntime{Version: "3.0.0-dev.1", SHA256: "dev-image"}}
	for channel, snapshot := range map[string]updateSnapshot{"stable": stable, "dev": dev} {
		if _, err := u.check(t.Context(), func(context.Context) updateSnapshot { return snapshot }, channel); err != nil {
			t.Fatal(err)
		}
	}
	started, finish, done := make(chan struct{}), make(chan struct{}), make(chan error, 1)
	go func() {
		done <- u.apply(t.Context(), func(context.Context) (bool, error) {
			close(started)
			<-finish
			return false, nil
		}, "dev")
	}()
	<-started
	got, err := u.check(t.Context(), func(context.Context) updateSnapshot {
		t.Error("check refetched during dev installation")
		return updateSnapshot{}
	}, "dev")
	if err != nil || !got.Updating || !got.Available || got.runtime != dev.runtime || got.Latest != dev.Latest {
		t.Errorf("dev installation snapshot=%+v / %v", got, err)
	}
	if err := u.apply(t.Context(), func(context.Context) (bool, error) {
		t.Error("second dev apply overlapped installation")
		return false, nil
	}, "dev"); err == nil {
		t.Error("second dev apply was not rejected")
	}
	if got := u.current("stable"); got != stable {
		t.Errorf("dev apply changed stable: %+v", got)
	}
	close(finish)
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	dev.Available = false
	if got := u.current("dev"); got != dev {
		t.Fatalf("dev apply completion=%+v, want %+v", got, dev)
	}
	if got := u.current("stable"); got != stable {
		t.Fatalf("dev completion changed stable: %+v", got)
	}
}

type channelSwitchProvider struct {
	fixtureUpdateProvider
	check func(context.Context) (*updater.Release, error)
}

func (p *channelSwitchProvider) Check(ctx context.Context, _ updater.CheckRequest) (*updater.Release, error) {
	return p.check(ctx)
}

func TestRefreshClientDiscardsResultsAfterChannelSwitch(t *testing.T) {
	for _, result := range []string{"available", "current", "error"} {
		t.Run(result, func(t *testing.T) {
			d := newTelemetryDesktop(t)
			d.clientVersion, d.clientNotes, d.clientSource, d.clientError = "old", "old notes", "stable", "old error"
			provider := &channelSwitchProvider{check: func(ctx context.Context) (*updater.Release, error) {
				p := d.m.Preferences()
				p.ClientChannel = "dev"
				if err := d.savePreferences(p); err != nil {
					t.Fatal(err)
				}
				if ctx.Err() != context.Canceled {
					t.Error("in-flight updater check was not canceled")
				}
				switch result {
				case "available":
					return &updater.Release{Version: "3.0.0", Notes: "stale notes", Channel: "stable"}, nil
				case "error":
					return nil, errors.New("stale failure")
				default:
					return nil, nil
				}
			}}
			client := updater.New(fixtureUpdateHost{})
			if err := client.Init(updater.Config{CurrentVersion: "1.0.0", Providers: []updater.Provider{provider}, Window: updater.WindowNone}); err != nil {
				t.Fatal(err)
			}
			d.app = &application.App{Updater: client}
			if err := d.refreshClient(t.Context()); !errors.Is(err, context.Canceled) {
				t.Fatalf("stale check error=%v", err)
			}
			if d.clientVersion != "" || d.clientNotes != "" || d.clientError != "" || d.clientSource != "dev" || d.updateCancel != nil {
				t.Fatalf("stale check repopulated metadata: %q %q %q %q, cancel cleared=%v", d.clientVersion, d.clientNotes, d.clientError, d.clientSource, d.updateCancel == nil)
			}
		})
	}
}

func TestUpdateCheckDiscardsSnapshotAfterChannelSwitch(t *testing.T) {
	d := newTelemetryDesktop(t)
	previous := updateSnapshot{Latest: "previous stable"}
	checked := time.Now().Add(-2 * minUpdateCheckInterval)
	d.updates.snapshot, d.updates.checked = previous, checked
	d.updates.fetch = func(context.Context) updateSnapshot {
		p := d.m.Preferences()
		p.ClientChannel = "dev"
		if err := d.savePreferences(p); err != nil {
			t.Fatal(err)
		}
		return updateSnapshot{Latest: "mixed channels", Available: true}
	}
	if _, err := d.checkUpdates(t.Context()); !errors.Is(err, context.Canceled) {
		t.Fatalf("channel switch error=%v", err)
	}
	if d.updates.current("stable") != previous || d.updates.checked != checked || d.updates.running != nil || d.updates.current("dev") != (updateSnapshot{}) {
		t.Fatal("channel switch cached an obsolete snapshot")
	}
	d.updates.fetch = func(context.Context) updateSnapshot { return updateSnapshot{Latest: "fresh dev"} }
	if got, err := d.checkUpdates(t.Context()); err != nil || got.Latest != "fresh dev" {
		t.Fatalf("new-channel retry=%+v / %v", got, err)
	}
}

func TestApplyUpdatesDoesNotOverlapClientCheck(t *testing.T) {
	d := newTelemetryDesktop(t)
	provider := &channelSwitchProvider{check: func(context.Context) (*updater.Release, error) {
		if err := d.applyUpdates(t.Context()); err == nil || err.Error() != "update already running" {
			t.Errorf("apply overlapped the shared client check: %v", err)
		}
		return nil, nil
	}}
	client := updater.New(fixtureUpdateHost{})
	if err := client.Init(updater.Config{CurrentVersion: "1.0.0", Providers: []updater.Provider{provider}, Window: updater.WindowNone}); err != nil {
		t.Fatal(err)
	}
	d.app = &application.App{Updater: client}
	if err := d.refreshClient(t.Context()); err != nil {
		t.Fatal(err)
	}
}
