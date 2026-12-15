//go:build !windows

package main

import (
	"os/exec"
	"runtime"
	"strings"
)

func DetectPlatform() (string, string, error) {
	osName, err := detectOS()
	if err != nil {
		return "", "", err
	}
	if out, err := exec.Command("uname", "-m").Output(); err == nil {
		if arch := normalizeArch(strings.TrimSpace(string(out))); arch == "amd64" || arch == "arm64" {
			return osName, arch, nil
		}
	}
	return osName, normalizeArch(runtime.GOARCH), nil
}
