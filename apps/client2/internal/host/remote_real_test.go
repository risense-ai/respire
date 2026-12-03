//go:build linux || windows || (darwin && cgo)

package host

import (
	"errors"
	"net"
	"net/url"
	"strings"
	"testing"
)

func TestRealRuntimeRemoteModeFlow(t *testing.T) {
	local, _ := realRuntimeManager(t)
	ctx := realRuntimeContext(t)
	t.Cleanup(func() {
		if err := local.Stop(true); err != nil {
			t.Error(err)
		}
	})
	if err := local.Start(); err != nil {
		t.Fatal(err)
	}
	if _, err := local.runtimeUnlockToken(); err != nil {
		t.Fatal(err)
	}
	token, err := local.ResetLanToken(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := local.SetAllowLan(ctx, true); err != nil {
		t.Fatal(err)
	}
	endpoint, err := url.Parse(local.ActiveEndpoint())
	if err != nil {
		t.Fatal(err)
	}
	addresses, err := net.InterfaceAddrs()
	if err != nil {
		t.Fatal(err)
	}
	lan := false
	for _, address := range addresses {
		ip, _, err := net.ParseCIDR(address.String())
		if err == nil && ip.To4() != nil && !ip.IsLoopback() && !ip.IsUnspecified() && !ip.IsLinkLocalUnicast() && ip.IsPrivate() {
			endpoint.Host = net.JoinHostPort(ip.String(), endpoint.Port())
			lan = true
			break
		}
	}
	remote := remoteTestManager(t)
	state, err := remote.ConfigureRemote(ctx, "remote", endpoint.String(), token)
	if err != nil || !state.Connected {
		t.Fatalf("remote connection: %+v %v", state, err)
	}
	health, _, err := remote.Health(ctx)
	if err != nil || !remote.RemoteState(ctx, health, err).Connected {
		t.Fatalf("remote health: %v", err)
	}
	t.Logf("remote health endpoint=%s connected=%t", endpoint, state.Connected)
	if !errors.Is(remote.Start(), ErrRemoteModeHostActionDisabled) || !errors.Is(remote.Stop(false), ErrRemoteModeHostActionDisabled) {
		t.Fatal("remote host action was allowed")
	}
	state, err = remote.ConfigureRemote(ctx, "remote", endpoint.String(), strings.Repeat("wrong", 9))
	if err != nil {
		t.Fatal(err)
	}
	if lan {
		if state.Connected || !strings.Contains(state.LastError, "401") {
			t.Fatalf("wrong-token health: %+v", state)
		}
		t.Log("wrong-token health returned 401; host-local actions refused")
	} else {
		// Runtime deliberately exempts loopback health from LAN authentication.
		t.Log("no non-loopback IPv4: loopback health verified; wrong-token health 401 is not applicable")
	}
}
