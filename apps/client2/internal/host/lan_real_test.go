package host

import "testing"

func TestRealRuntimeLanToggleAndTokenFlow(t *testing.T) {
	m, _ := realRuntimeManager(t)
	ctx := realRuntimeContext(t)
	t.Cleanup(func() { _ = m.Stop(true) })
	if err := m.Start(); err != nil {
		t.Fatalf("start Runtime: %v", err)
	}
	if _, err := m.runtimeUnlockToken(); err != nil {
		t.Fatalf("seed runtime token: %v", err)
	}

	readState := func() LanState {
		t.Helper()
		health, _, err := m.Health(ctx)
		if err != nil {
			t.Fatalf("read Runtime health: %v", err)
		}
		return m.LanState(ctx, health, nil)
	}
	state := readState()
	if state.LanEnabled || state.LanConfigured || state.LanTokenSource != "none" || !state.RuntimeRunning {
		t.Fatalf("initial LAN state: %+v", state)
	}

	// Enabling LAN requires a configured token.
	if _, err := m.ResetLanToken(ctx); err != nil {
		t.Fatalf("configure initial LAN token: %v", err)
	}
	state, err := m.SetAllowLan(ctx, true)
	if err != nil {
		t.Fatalf("enable LAN: %v", err)
	}
	if !state.LanEnabled || !state.LanConfigured || !state.Restarted {
		t.Fatalf("enabled LAN state: %+v", state)
	}

	token, err := m.ResetLanToken(ctx)
	if err != nil {
		t.Fatalf("reset LAN token: %v", err)
	}
	if !validLanToken(token) {
		t.Fatal("Runtime returned an invalid LAN token")
	}
	if state = readState(); state.LanTokenSource != "hash" {
		t.Fatalf("LAN state after token reset: %+v", state)
	}

	if err := m.RevokeLanToken(ctx); err != nil {
		t.Fatalf("revoke LAN token: %v", err)
	}
	if state = readState(); state.LanTokenSource != "none" {
		t.Fatalf("LAN state after token revocation: %+v", state)
	}

	state, err = m.SetAllowLan(ctx, false)
	if err != nil {
		t.Fatalf("disable LAN: %v", err)
	}
	if state.LanEnabled || state.LanConfigured || !state.Restarted {
		t.Fatalf("disabled LAN state: %+v", state)
	}
}
