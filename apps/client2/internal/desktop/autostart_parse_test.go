package desktop

import (
	"os"
	"path/filepath"
	"testing"
)

func TestStartupApprovedBlocked(t *testing.T) {
	cases := []struct {
		value []byte
		want  bool
	}{
		{[]byte{0x02}, false},
		{[]byte{0x03}, true},
		{[]byte{0x06}, false},
		{[]byte{0x07}, true},
		{nil, false},
	}
	for _, test := range cases {
		if got := startupApprovedBlocked(test.value); got != test.want {
			t.Fatalf("startupApprovedBlocked(%v) = %v, want %v", test.value, got, test.want)
		}
	}
}

func TestSplitAutostartCommand(t *testing.T) {
	cases := []struct {
		command string
		exe     string
		args    string
	}{
		{`"C:\Program Files\Respire\Respire.exe" --tray`, `C:\Program Files\Respire\Respire.exe`, "--tray"},
		{`C:\Respire\Respire.exe --tray --minimized`, `C:\Respire\Respire.exe`, "--tray --minimized"},
		{`"C:\Respire\Respire.exe"`, `C:\Respire\Respire.exe`, ""},
		{`C:\Respire\Respire.exe`, `C:\Respire\Respire.exe`, ""},
	}
	for _, test := range cases {
		exe, args := splitAutostartCommand(test.command)
		if exe != test.exe || args != test.args {
			t.Fatalf("splitAutostartCommand(%q) = (%q, %q), want (%q, %q)", test.command, exe, args, test.exe, test.args)
		}
	}
}

func TestRepairedAutostartCommand(t *testing.T) {
	dir := t.TempDir()
	exe := filepath.Join(dir, "Respire.exe")

	stale := filepath.Join(dir, "respire-old.exe")
	got, ok := repairedAutostartCommand(`"`+stale+`" --tray --minimized`, exe)
	if !ok || got != `"`+exe+`" --tray --minimized` {
		t.Fatalf("stale entry was not healed: ok=%v got=%q", ok, got)
	}

	got, ok = repairedAutostartCommand(`"`+stale+`"`, exe)
	if !ok || got != `"`+exe+`" --tray` {
		t.Fatalf("missing args must default to --tray: ok=%v got=%q", ok, got)
	}

	if _, ok := repairedAutostartCommand(`"`+exe+`" --tray`, exe); ok {
		t.Fatal("matching path must not be rewritten")
	}
	if _, ok := repairedAutostartCommand(`"`+filepath.Join(dir, "other.exe")+`" --tray`, exe); ok {
		t.Fatal("non-Respire executable must not be rewritten")
	}

	existing := filepath.Join(dir, "respire-existing.exe")
	if err := os.WriteFile(existing, nil, 0600); err != nil {
		t.Fatalf("write existing executable: %v", err)
	}
	if _, ok := repairedAutostartCommand(`"`+existing+`" --tray`, exe); ok {
		t.Fatal("existing executable must not be rewritten")
	}
}

func TestIsRespireExecutable(t *testing.T) {
	cases := []struct {
		path string
		want bool
	}{
		{`C:\Program Files\Respire\Respire.exe`, true},
		{`C:\Program Files\Respire\respire-beta.exe`, true},
		{`C:\Program Files\Other\Respire.exe`, true},
		{`C:\Program Files\Respire\other.exe`, false},
		{`C:\Program Files\Respire\Respire`, false},
		{`C:\Program Files\Respire\Respire.exe.bak`, false},
		{`/opt/respire/respire.exe`, true},
		{`respire.exe`, true},
		{``, false},
	}
	for _, test := range cases {
		if got := isRespireExecutable(test.path); got != test.want {
			t.Fatalf("isRespireExecutable(%q) = %v, want %v", test.path, got, test.want)
		}
	}
}
