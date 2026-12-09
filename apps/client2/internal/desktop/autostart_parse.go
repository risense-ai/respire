package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
)

func startupApprovedBlocked(value []byte) bool {
	return len(value) > 0 && value[0]&1 == 1
}

func repairedAutostartCommand(command, exe string) (string, bool) {
	recorded, args := splitAutostartCommand(command)
	if recorded == "" || strings.EqualFold(filepath.Clean(recorded), filepath.Clean(exe)) {
		return "", false
	}
	if !isRespireExecutable(recorded) {
		return "", false
	}
	if _, err := os.Stat(recorded); !errors.Is(err, os.ErrNotExist) {
		return "", false
	}
	args = strings.TrimSpace(args)
	if args == "" {
		args = "--tray"
	}
	return `"` + exe + `" ` + args, true
}

func splitAutostartCommand(command string) (string, string) {
	command = strings.TrimSpace(command)
	if command == "" {
		return "", ""
	}
	if command[0] == '"' {
		if end := strings.IndexByte(command[1:], '"'); end >= 0 {
			return command[1 : 1+end], strings.TrimSpace(command[2+end:])
		}
		return command[1:], ""
	}
	if end := strings.IndexAny(command, " \t"); end >= 0 {
		return command[:end], strings.TrimSpace(command[end:])
	}
	return command, ""
}

func isRespireExecutable(path string) bool {
	if end := strings.LastIndexAny(path, `\/`); end >= 0 {
		path = path[end+1:]
	}
	name := strings.ToLower(path)
	return strings.HasPrefix(name, "respire") && strings.HasSuffix(name, ".exe")
}
