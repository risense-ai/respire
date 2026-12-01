//go:build windows

package desktop

import (
	"os/exec"
	"syscall"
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

func TestConfigurePluginCommandPreservesExistingSysProcAttr(t *testing.T) {
	cmd := exec.Command("cmd", "/C", "echo", "ok")
	cmd.SysProcAttr = &syscall.SysProcAttr{
		CreationFlags: windows.CREATE_NEW_PROCESS_GROUP,
	}
	configurePluginCommand(cmd)
	if !cmd.SysProcAttr.HideWindow {
		t.Fatal("HideWindow must be true")
	}
	if cmd.SysProcAttr.CreationFlags&windows.CREATE_NEW_PROCESS_GROUP == 0 {
		t.Fatalf("CreationFlags dropped existing flag: %#x", cmd.SysProcAttr.CreationFlags)
	}
	if cmd.SysProcAttr.CreationFlags&windows.CREATE_NO_WINDOW == 0 {
		t.Fatalf("CreationFlags missing CREATE_NO_WINDOW: %#x", cmd.SysProcAttr.CreationFlags)
	}
}
