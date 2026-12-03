//go:build linux || darwin

package host

import (
	"os"
	"syscall"
)

func openLanCredential(path string) (*os.File, error) {
	return os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
}
