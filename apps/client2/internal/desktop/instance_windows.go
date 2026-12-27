package desktop

import (
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"

	"golang.org/x/sys/windows"
)

const defaultClient2UniqueID = "ai.risense.respire.client2"

func defaultInstancePIDPath() string {
	root := os.Getenv("LOCALAPPDATA")
	if root == "" {
		return ""
	}
	return filepath.Join(root, "Respire", "client2.pid")
}

func instanceControlNames(uniqueID string) (string, string) {
	suffix := strings.TrimPrefix(uniqueID, defaultClient2UniqueID)
	return `Local\RespireClient2Singleton` + suffix, `Local\RespireClient2QuitEvent` + suffix
}

func acquireInstanceControl(uniqueID string, onQuit func()) (func(), error) {
	mutexName, quitName := instanceControlNames(uniqueID)
	name, err := windows.UTF16PtrFromString(mutexName)
	if err != nil {
		return nil, err
	}
	// The handle keeps the named object alive; no thread-affine ownership is needed.
	mutex, err := windows.CreateMutex(nil, false, name)
	if err != nil {
		if mutex != 0 {
			windows.CloseHandle(mutex)
		}
		return nil, fmt.Errorf("acquire desktop instance: %w", err)
	}
	name, err = windows.UTF16PtrFromString(quitName)
	if err != nil {
		windows.CloseHandle(mutex)
		return nil, err
	}
	quit, err := windows.CreateEvent(nil, 0, 0, name)
	if err != nil && err != windows.ERROR_ALREADY_EXISTS {
		windows.CloseHandle(mutex)
		return nil, err
	}
	stop, err := windows.CreateEvent(nil, 0, 0, nil)
	if err != nil {
		windows.CloseHandle(quit)
		windows.CloseHandle(mutex)
		return nil, err
	}
	pidPath := ""
	if uniqueID == defaultClient2UniqueID {
		if path := defaultInstancePIDPath(); path != "" {
			if err := os.MkdirAll(filepath.Dir(path), 0700); err == nil {
				if err := os.WriteFile(path, []byte(strconv.Itoa(os.Getpid())), 0600); err == nil {
					pidPath = path
				}
			}
		}
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			event, err := windows.WaitForMultipleObjects([]windows.Handle{stop, quit}, false, windows.INFINITE)
			if err != nil || event != windows.WAIT_OBJECT_0+1 {
				return
			}
			onQuit()
		}
	}()
	var once sync.Once
	return func() {
		once.Do(func() {
			if pidPath != "" {
				_ = os.Remove(pidPath)
			}
			windows.SetEvent(stop)
			<-done
			windows.CloseHandle(stop)
			windows.CloseHandle(quit)
			windows.CloseHandle(mutex)
		})
	}, nil
}
