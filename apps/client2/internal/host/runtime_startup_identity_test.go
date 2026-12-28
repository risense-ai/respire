package host

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestStartupUsesHeldIdentity(t *testing.T) {
	for _, mode := range []string{"ok", "wrong-account"} {
		t.Run(mode, func(t *testing.T) {
			m := standaloneTestManager(t)
			info := standaloneTestSelection(t, m)
			t.Setenv("RESPIRE_TEST_STARTUP_CONTROL", mode)
			// Any redundant fixed read must fail; the native Held/Finish path
			// alone owns the expected account during startup and reuse.
			t.Setenv("RESPIRE_TEST_PROFILE_IDENTITY", "exit")
			startupFixtureHealth(t, m)
			health, err := m.startDetached(startupTestContext(t), info)
			if mode == "ok" {
				if err != nil {
					t.Fatal(err)
				}
				cleanupFixtureServing(t, m, health)
				if reused, err := m.startDetached(startupTestContext(t), info); err != nil || reused != health {
					t.Fatalf("reuse must retain Held owner: %+v, %v", reused, err)
				}
			} else {
				if err == nil || health != (HealthInfo{}) {
					t.Fatal("wrong Held account admitted a serving owner")
				}
				requireFixtureServingExited(t, m)
			}
			if _, err := os.Stat(filepath.Join(m.DataRoot, "fixture-profile-identity.json")); !errors.Is(err, os.ErrNotExist) {
				t.Fatalf("startup invoked a redundant identity helper: %v", err)
			}
			requireFixtureHelperExited(t, m)
		})
	}
}

func TestProfileIdentityCallerCancellation(t *testing.T) {
	for _, operation := range []string{"scope", "stop-selected", "stop-owned"} {
		t.Run(operation, func(t *testing.T) {
			m := standaloneTestManager(t)
			info := standaloneTestSelection(t, m)
			t.Setenv("RESPIRE_TEST_PROFILE_IDENTITY", "wait")
			ctx, cancel := context.WithCancel(startupTestContext(t))
			result := make(chan error, 1)
			done := make(chan struct{})
			go func() {
				defer close(done)
				var err error
				switch operation {
				case "scope":
					_, _, _, err = m.startupScope(ctx)
				case "stop-selected":
					err = m.stopSelectedDetached(ctx, HealthInfo{})
				case "stop-owned":
					err = m.stopOwnedDetached(ctx, HealthInfo{Version: info.Version, ImageSHA256: info.SHA256})
				}
				result <- err
			}()
			t.Cleanup(func() {
				cancel()
				// Also release a regressed Background helper so a fail-first
				// run still joins and reaps its owned child before returning.
				if err := os.WriteFile(filepath.Join(m.DataRoot, "fixture-profile-release"), nil, 0600); err != nil {
					t.Error(err)
				}
				select {
				case <-done:
				case <-time.After(5 * time.Second):
					t.Error("identity caller retained")
				}
			})
			var child struct {
				PID int `json:"pid"`
			}
			for child.PID == 0 {
				raw, err := os.ReadFile(filepath.Join(m.DataRoot, "fixture-profile-identity.json"))
				if err == nil {
					_ = json.Unmarshal(raw, &child)
				}
				if child.PID != 0 {
					break
				}
				select {
				case err := <-result:
					t.Fatalf("identity helper did not start: %v", err)
				case <-ctx.Done():
					t.Fatal("identity helper was not observed before caller deadline")
				case <-time.After(10 * time.Millisecond):
				}
			}
			cancel()
			select {
			case err := <-result:
				if !errors.Is(err, context.Canceled) {
					t.Fatalf("caller cancellation lost: %v", err)
				}
			case <-time.After(3 * time.Second):
				t.Fatal("caller cancellation did not stop identity helper")
			}
			birth, err := runtimeControlProcessBirth(startupTestContext(t), child.PID)
			if err != nil || birth != "" {
				t.Fatalf("identity helper retained: %q, %v", birth, err)
			}
		})
	}
}

func TestProfileIdentityCancelledBeforeImageRead(t *testing.T) {
	m := standaloneTestManager(t)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	_, err := m.runtimeProfileAccount(ctx, filepath.Join(m.DataRoot, "missing-image"), "", m.DataRoot, m.DataRoot)
	if err != context.Canceled {
		t.Fatalf("cancelled identity read inspected the image: %v", err)
	}
}
