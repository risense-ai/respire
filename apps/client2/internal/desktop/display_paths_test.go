package desktop

import (
	"bytes"
	"encoding/json"
	"runtime"
	"strings"
	"testing"

	"respire-client2/internal/host"
)

func TestDisplayPathsCleanText(t *testing.T) {
	cases := []struct {
		in   string
		want string
	}{
		{`\\?\C:\Users\tb16p\.rsrs\accounts\asura`, `C:\Users\tb16p\.rsrs\accounts\asura`},
		{`\\?\UNC\nas\share\respire`, `\\nas\share\respire`},
		{`open \\?\C:\Users\tb16p\.rsrs\runtime\secret: access denied`, `open C:\Users\tb16p\.rsrs\runtime\secret: access denied`},
		{`/Users/alice/.rsrs`, `/Users/alice/.rsrs`},
		{`/home/alice/.rsrs`, `/home/alice/.rsrs`},
	}
	for _, tc := range cases {
		if got := cleanDisplayText(tc.in); got != tc.want {
			t.Errorf("cleanDisplayText(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}

func TestDisplayPathsScrubDesktopResult(t *testing.T) {
	rawSystem := map[string]any{
		"status": map[string]any{
			"summary": map[string]any{
				"data_dir": `\\?\C:\Users\tb16p\.rsrs\accounts\asura`,
				"seq":      json.Number("9007199254740993123"),
			},
		},
	}
	gotSystem, err := json.Marshal(scrubDesktopResult(rawSystem))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(gotSystem), `\\?\`) {
		t.Fatalf("expected verbatim prefix stripped from system map, got %s", gotSystem)
	}
	if !strings.Contains(string(gotSystem), `9007199254740993123`) {
		t.Fatalf("expected large integer precision preserved, got %s", gotSystem)
	}

	acctOp := host.Operation{
		Name:     "account_list",
		Envelope: json.RawMessage(`{"accounts":[{"name":"main","dir":"\\\\?\\C:\\Users\\tb16p\\.rsrs"}]}`),
	}
	scrubbedAcct := scrubDesktopResult(acctOp).(host.Operation)
	if bytes.Contains(scrubbedAcct.Envelope, winVerbatimJSON) {
		t.Fatalf("expected account_list envelope scrubbed, got %s", scrubbedAcct.Envelope)
	}

	memEnvelope := json.RawMessage(`{"body":"Win32 uses \\\\?\\C:\\\\ paths"}`)
	memOp := host.Operation{
		Name:     "memory_show",
		Envelope: memEnvelope,
		Error:    `open \\?\C:\foo: err`,
	}
	scrubbedMem := scrubDesktopResult(memOp).(host.Operation)
	if !bytes.Equal(scrubbedMem.Envelope, memEnvelope) {
		t.Fatalf("expected memory_show envelope untouched: got %s want %s", scrubbedMem.Envelope, memEnvelope)
	}
	if scrubbedMem.Error != `open C:\foo: err` {
		t.Fatalf("expected memory_show error cleaned, got %q", scrubbedMem.Error)
	}
}

func TestAllowModelRevealPathStripsVerbatimPrefix(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("windows path test")
	}
	abs, ok, err := allowModelRevealPath(
		`\\?\C:\Users\tb16p\.rsrs`,
		`\\?\C:\Users\tb16p\.rsrs\models`,
		`C:\Users\tb16p\.rsrs\models\granite\model.onnx`,
	)
	if err != nil {
		t.Fatal(err)
	}
	if !ok {
		t.Fatalf("expected model reveal path allowed, abs=%q", abs)
	}
	if strings.Contains(abs, `\\?\`) {
		t.Fatalf("expected clean DOS path, got %q", abs)
	}
}
