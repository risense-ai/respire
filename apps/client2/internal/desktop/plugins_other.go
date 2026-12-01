//go:build !windows

package desktop

import "os/exec"

func configurePluginCommand(*exec.Cmd) {}
