package main

import (
	"fmt"
	"runtime"
)

func normalizeArch(raw string) string {
	switch raw {
	case "amd64", "x86_64", "x64":
		return "amd64"
	case "arm64", "aarch64":
		return "arm64"
	default:
		return raw
	}
}

func detectOS() (string, error) {
	switch runtime.GOOS {
	case "windows", "darwin", "linux":
		return runtime.GOOS, nil
	default:
		return "", fmt.Errorf("unsupported OS: %s", runtime.GOOS)
	}
}
