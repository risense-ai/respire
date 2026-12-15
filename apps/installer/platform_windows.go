//go:build windows

package main

import (
	"runtime"

	"golang.org/x/sys/windows"
)

const (
	imageFileMachineAMD64 uint16 = 0x8664
	imageFileMachineARM64 uint16 = 0xAA64
)

func DetectPlatform() (string, string, error) {
	osName, err := detectOS()
	if err != nil {
		return "", "", err
	}
	var processMachine, nativeMachine uint16
	if err := windows.IsWow64Process2(windows.CurrentProcess(), &processMachine, &nativeMachine); err == nil {
		switch nativeMachine {
		case imageFileMachineARM64:
			return osName, "arm64", nil
		case imageFileMachineAMD64:
			return osName, "amd64", nil
		}
	}
	return osName, normalizeArch(runtime.GOARCH), nil
}
