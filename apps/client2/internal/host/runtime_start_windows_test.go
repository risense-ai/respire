//go:build windows

package host

import (
	"slices"
	"testing"

	"golang.org/x/sys/windows"
)

func TestRuntimeServingCommandSetsDetachedMarker(t *testing.T) {
	cmd := runtimeServingCommand("rsrs-runtime.exe", `C:\data`, "127.0.0.1", "15169", "")
	if !slices.Contains(cmd.Env, "RSRS_RUNTIME_DETACHED_CHILD=1") {
		t.Fatalf("runtimeServingCommand missing RSRS_RUNTIME_DETACHED_CHILD=1")
	}
	if cmd.SysProcAttr == nil || !cmd.SysProcAttr.HideWindow {
		t.Fatal("runtimeServingCommand must set HideWindow=true")
	}
	wantFlags := uint32(windows.CREATE_NO_WINDOW | windows.CREATE_NEW_PROCESS_GROUP)
	if cmd.SysProcAttr.CreationFlags&wantFlags != wantFlags {
		t.Fatalf("CreationFlags = %#x, want %#x", cmd.SysProcAttr.CreationFlags, wantFlags)
	}
}
