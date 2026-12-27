package desktop

import (
	"errors"
	"fmt"
	"os"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func TestInstanceControlQuitAndRelease(t *testing.T) {
	id := fmt.Sprintf("ai.risense.respire.client2.test-%d-%d", os.Getpid(), time.Now().UnixNano())
	mutexName, eventName := instanceControlNames(id)
	if got, _ := instanceControlNames("ai.risense.respire.client2"); got != `Local\RespireClient2Singleton` {
		t.Fatal(got)
	}
	quit := make(chan struct{}, 1)
	closeFn, err := acquireInstanceControl(id, func() { quit <- struct{}{} })
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(closeFn)
	if duplicate, err := acquireInstanceControl(id, func() {}); err == nil {
		duplicate()
		t.Fatal("second instance acquired the singleton")
	} else if !errors.Is(err, windows.ERROR_ALREADY_EXISTS) {
		t.Fatalf("expected ERROR_ALREADY_EXISTS, got %v", err)
	}
	name, err := windows.UTF16PtrFromString(eventName)
	if err != nil {
		t.Fatal(err)
	}
	event, err := windows.OpenEvent(windows.EVENT_MODIFY_STATE, false, name)
	if err != nil {
		t.Fatal(err)
	}
	if err := windows.SetEvent(event); err != nil {
		windows.CloseHandle(event)
		t.Fatal(err)
	}
	windows.CloseHandle(event)
	select {
	case <-quit:
	case <-time.After(3 * time.Second):
		t.Fatal("quit event did not invoke callback")
	}
	closeFn()
	name, _ = windows.UTF16PtrFromString(mutexName)
	if handle, err := windows.OpenMutex(windows.SYNCHRONIZE, false, name); err == nil {
		windows.CloseHandle(handle)
		t.Fatal("singleton survived close")
	}
	closeAgain, err := acquireInstanceControl(id, func() {})
	if err != nil {
		t.Fatalf("reacquire after close: %v", err)
	}
	closeAgain()
}
