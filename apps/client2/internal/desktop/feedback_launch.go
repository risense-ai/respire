package desktop

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

// launchFeedbackAgent opens a visible OS terminal running the chosen AI CLI
// with a short instruction pointing at the temporary prompt file, avoiding
// large command-line payloads on Windows.
func launchFeedbackAgent(binary, promptPath string) error {
	instruction := fmt.Sprintf("Read and follow the instructions in %s", promptPath)
	switch runtime.GOOS {
	case "windows":
		escapedBin := strings.ReplaceAll(binary, `"`, `""`)
		escapedInstr := strings.ReplaceAll(instruction, `"`, `""`)
		scriptPath := filepath.Join(os.TempDir(), fmt.Sprintf("respire-issue-launch-%d.cmd", time.Now().UTC().UnixNano()))
		script := fmt.Sprintf("@echo off\r\nchcp 65001 >nul\r\n\"%s\" \"%s\"\r\n", escapedBin, escapedInstr)
		if err := os.WriteFile(scriptPath, []byte(script), 0600); err != nil {
			return err
		}
		cmd := exec.Command("cmd.exe", "/C", "start", "Respire Issue Assistant", "cmd.exe", "/K", scriptPath)
		return cmd.Start()
	case "darwin":
		scriptPath := filepath.Join(os.TempDir(), fmt.Sprintf("respire-issue-launch-%d.command", time.Now().UTC().UnixNano()))
		script := fmt.Sprintf("#!/bin/sh\nexec %s %s\n", shellQuotePOSIX(binary), shellQuotePOSIX(instruction))
		if err := os.WriteFile(scriptPath, []byte(script), 0700); err != nil {
			return err
		}
		cmd := exec.Command("open", "-a", "Terminal", scriptPath)
		return cmd.Start()
	default:
		line := fmt.Sprintf("%s %s", shellQuotePOSIX(binary), shellQuotePOSIX(instruction))
		candidates := []struct {
			bin  string
			args []string
		}{
			{"x-terminal-emulator", []string{"-e", "sh", "-c", line + "; exec sh"}},
			{"gnome-terminal", []string{"--", "sh", "-c", line + "; exec sh"}},
			{"konsole", []string{"-e", "sh", "-c", line + "; exec sh"}},
			{"xfce4-terminal", []string{"-e", "sh -c " + shellQuotePOSIX(line+"; exec sh")}},
			{"xterm", []string{"-e", "sh", "-c", line + "; exec sh"}},
		}
		for _, c := range candidates {
			if _, err := exec.LookPath(c.bin); err == nil {
				return exec.Command(c.bin, c.args...).Start()
			}
		}
		return fmt.Errorf("no supported terminal emulator found; prompt saved at %s", promptPath)
	}
}

func shellQuotePOSIX(s string) string {
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}
