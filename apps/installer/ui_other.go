//go:build !windows

package main

import "fmt"

type ProgressUI interface {
	SetStatus(text string)
	SetProgress(pct int)
	Close()
}

type terminalUI struct {
	silent  bool
	lastPct int
}

func NewProgressUI(silent bool, _ func()) ProgressUI {
	return &terminalUI{silent: silent, lastPct: -1}
}

func (u *terminalUI) SetStatus(text string) {
	if !u.silent {
		fmt.Println(text)
	}
}

func (u *terminalUI) SetProgress(pct int) {
	if u.silent {
		return
	}
	if pct/10 != u.lastPct/10 || pct == 100 {
		u.lastPct = pct
		fmt.Printf("\rDownloading... %d%%", pct)
		if pct == 100 {
			fmt.Println()
		}
	}
}

func (u *terminalUI) Close() {}
