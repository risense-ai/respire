//go:build windows

package main

import (
	"fmt"
	"runtime"
	"sync"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
)

type ProgressUI interface {
	SetStatus(text string)
	SetProgress(pct int)
	Close()
}

type consoleUI struct {
	silent bool
}

func (c consoleUI) SetStatus(text string) {
	if !c.silent {
		fmt.Println(text)
	}
}

func (c consoleUI) SetProgress(_ int) {}
func (c consoleUI) Close()            {}

var (
	user32               = windows.NewLazySystemDLL("user32.dll")
	kernel32             = windows.NewLazySystemDLL("kernel32.dll")
	comctl32             = windows.NewLazySystemDLL("comctl32.dll")
	procGetModuleHandleW = kernel32.NewProc("GetModuleHandleW")
	procInitCommonCtrls  = comctl32.NewProc("InitCommonControlsEx")
	procRegisterClassExW = user32.NewProc("RegisterClassExW")
	procCreateWindowExW  = user32.NewProc("CreateWindowExW")
	procShowWindow       = user32.NewProc("ShowWindow")
	procGetMessageW      = user32.NewProc("GetMessageW")
	procTranslateMessage = user32.NewProc("TranslateMessage")
	procDispatchMessageW = user32.NewProc("DispatchMessageW")
	procDefWindowProcW   = user32.NewProc("DefWindowProcW")
	procPostQuitMessage  = user32.NewProc("PostQuitMessage")
	procPostMessageW     = user32.NewProc("PostMessageW")
	procSetWindowTextW   = user32.NewProc("SetWindowTextW")
	procSendMessageW     = user32.NewProc("SendMessageW")
	procDestroyWindow    = user32.NewProc("DestroyWindow")
)

const (
	wsOverlapped   = 0x00000000
	wsCaption      = 0x00C00000
	wsSysMenu      = 0x00080000
	wsVisible      = 0x10000000
	wsChild        = 0x40000000
	wmDestroy      = 0x0002
	wmClose        = 0x0010
	pbmSetRange    = 0x0401
	pbmSetPos      = 0x0402
	swShow         = 5
	iccProgress    = 0x00000020
)

type initCommonControlsEx struct {
	dwSize uint32
	dwICC  uint32
}

type wndClassExW struct {
	cbSize        uint32
	style         uint32
	lpfnWndProc   uintptr
	cbClsExtra    int32
	cbWndExtra    int32
	hInstance     uintptr
	hIcon         uintptr
	hCursor       uintptr
	hbrBackground uintptr
	lpszMenuName  *uint16
	lpszClassName *uint16
	hIconSm       uintptr
}

type winMsg struct {
	hwnd    uintptr
	message uint32
	wParam  uintptr
	lParam  uintptr
	time    uint32
	pt      struct{ x, y int32 }
}

type win32UI struct {
	hwnd     uintptr
	lblHwnd  uintptr
	barHwnd  uintptr
	ready    chan struct{}
	closeOnce sync.Once
}

func NewProgressUI(silent bool, onCancel func()) ProgressUI {
	if silent {
		return consoleUI{silent: true}
	}
	ui := &win32UI{ready: make(chan struct{})}
	go ui.run(onCancel)
	<-ui.ready
	if ui.hwnd == 0 {
		return consoleUI{silent: false}
	}
	return ui
}

func (u *win32UI) run(onCancel func()) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	icc := initCommonControlsEx{dwSize: uint32(unsafe.Sizeof(initCommonControlsEx{})), dwICC: iccProgress}
	_, _, _ = procInitCommonCtrls.Call(uintptr(unsafe.Pointer(&icc)))

	hInst, _, _ := procGetModuleHandleW.Call(0)
	clsName, _ := windows.UTF16PtrFromString("RespireInstallerProgress")
	wndProc := syscall.NewCallback(func(hwnd uintptr, msg uint32, wParam, lParam uintptr) uintptr {
		switch msg {
		case wmClose:
			if onCancel != nil {
				onCancel()
			}
			_, _, _ = procDestroyWindow.Call(hwnd)
			return 0
		case wmDestroy:
			_, _, _ = procPostQuitMessage.Call(0)
			return 0
		}
		ret, _, _ := procDefWindowProcW.Call(hwnd, uintptr(msg), wParam, lParam)
		return ret
	})

	wc := wndClassExW{
		cbSize:        uint32(unsafe.Sizeof(wndClassExW{})),
		lpfnWndProc:   wndProc,
		hInstance:     hInst,
		hbrBackground: 6, // COLOR_WINDOW + 1
		lpszClassName: clsName,
	}
	_, _, _ = procRegisterClassExW.Call(uintptr(unsafe.Pointer(&wc)))

	title, _ := windows.UTF16PtrFromString("Respire Setup")
	hwnd, _, _ := procCreateWindowExW.Call(
		0, uintptr(unsafe.Pointer(clsName)), uintptr(unsafe.Pointer(title)),
		wsOverlapped|wsCaption|wsSysMenu|wsVisible,
		300, 300, 420, 140, 0, 0, hInst, 0,
	)
	u.hwnd = hwnd
	if hwnd != 0 {
		staticCls, _ := windows.UTF16PtrFromString("STATIC")
		initText, _ := windows.UTF16PtrFromString("Preparing Respire installation...")
		u.lblHwnd, _, _ = procCreateWindowExW.Call(0, uintptr(unsafe.Pointer(staticCls)), uintptr(unsafe.Pointer(initText)), wsChild|wsVisible, 20, 20, 360, 24, hwnd, 0, hInst, 0)

		barCls, _ := windows.UTF16PtrFromString("msctls_progress32")
		u.barHwnd, _, _ = procCreateWindowExW.Call(0, uintptr(unsafe.Pointer(barCls)), 0, wsChild|wsVisible, 20, 56, 360, 22, hwnd, 0, hInst, 0)
		_, _, _ = procSendMessageW.Call(u.barHwnd, pbmSetRange, 0, uintptr(100<<16))
		_, _, _ = procShowWindow.Call(hwnd, swShow)
	}
	close(u.ready)

	var m winMsg
	for {
		ret, _, _ := procGetMessageW.Call(uintptr(unsafe.Pointer(&m)), 0, 0, 0)
		if int32(ret) <= 0 {
			break
		}
		_, _, _ = procTranslateMessage.Call(uintptr(unsafe.Pointer(&m)))
		_, _, _ = procDispatchMessageW.Call(uintptr(unsafe.Pointer(&m)))
	}
}

func (u *win32UI) SetStatus(text string) {
	if u.lblHwnd == 0 {
		return
	}
	ptr, _ := windows.UTF16PtrFromString(text)
	_, _, _ = procSetWindowTextW.Call(u.lblHwnd, uintptr(unsafe.Pointer(ptr)))
}

func (u *win32UI) SetProgress(pct int) {
	if u.barHwnd == 0 {
		return
	}
	if pct < 0 {
		pct = 0
	}
	if pct > 100 {
		pct = 100
	}
	_, _, _ = procSendMessageW.Call(u.barHwnd, pbmSetPos, uintptr(pct), 0)
}

func (u *win32UI) Close() {
	u.closeOnce.Do(func() {
		if u.hwnd != 0 {
			_, _, _ = procPostMessageW.Call(u.hwnd, wmClose, 0, 0)
		}
	})
}
