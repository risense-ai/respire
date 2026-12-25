//go:build !windows

package desktop

import (
	"os/exec"
	"syscall"
	"time"
)

func configurePluginCommand(cmd *exec.Cmd) {
	if cmd.SysProcAttr == nil {
		cmd.SysProcAttr = &syscall.SysProcAttr{}
	}
	cmd.SysProcAttr.Setpgid = true
	cmd.WaitDelay = 2 * time.Second
	if cmd.Cancel != nil {
		cmd.Cancel = func() error {
			return syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		}
	}
}

func runConfiguredPluginCommand(cmd *exec.Cmd) error {
	return cmd.Run()
}
