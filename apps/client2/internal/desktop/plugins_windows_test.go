//go:build windows

package desktop

import (
	"os/exec"
	"testing"

	"golang.org/x/sys/windows"
)

func TestConfigurePluginCommandSetsNoWindow(t *testing.T) {
	cmd := exec.Command("cmd", "/C", "echo", "ok")
	configurePluginCommand(cmd)
	if cmd.SysProcAttr == nil {
		t.Fatal("SysProcAttr is nil")
	}
	if !cmd.SysProcAttr.HideWindow {
		t.Fatal("HideWindow must be true")
	}
	if cmd.SysProcAttr.CreationFlags&windows.CREATE_NO_WINDOW == 0 {
		t.Fatalf("CreationFlags missing CREATE_NO_WINDOW: %#x", cmd.SysProcAttr.CreationFlags)
	}
}
