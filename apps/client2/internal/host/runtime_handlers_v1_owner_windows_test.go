package host

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
	"golang.org/x/sys/windows"
)

func TestSignOwnerProofWithRetainedDeleteHandle(t *testing.T) {
	dataRoot := t.TempDir()
	credDir := filepath.Join(dataRoot, "runtime", ".owner-credentials-inst-win")
	if err := os.MkdirAll(credDir, 0o700); err != nil {
		t.Fatal(err)
	}
	credFile := filepath.Join(credDir, "secret")
	pathPtr, err := windows.UTF16PtrFromString(credFile)
	if err != nil {
		t.Fatal(err)
	}
	handle, err := windows.CreateFile(
		pathPtr,
		windows.GENERIC_WRITE|windows.DELETE,
		windows.FILE_SHARE_READ|windows.FILE_SHARE_DELETE,
		nil,
		windows.CREATE_NEW,
		windows.FILE_ATTRIBUTE_NORMAL,
		0,
	)
	if err != nil {
		t.Fatal(err)
	}
	writer := os.NewFile(uintptr(handle), credFile)
	t.Cleanup(func() { _ = writer.Close() })

	secret := bytes.Repeat([]byte{0x42}, 48)
	if _, err := writer.Write(secret); err != nil {
		t.Fatal(err)
	}
	if err := writer.Sync(); err != nil {
		t.Fatal(err)
	}

	if _, stdErr := os.ReadFile(credFile); !errors.Is(stdErr, windows.ERROR_SHARING_VIOLATION) {
		t.Fatalf("expected ERROR_SHARING_VIOLATION from os.ReadFile while writer holds DELETE handle, got %v", stdErr)
	}

	m := &Manager{DataRoot: dataRoot}
	health := &runtimesdk.HealthResponse{
		Capabilities: []string{"openapi.v1", "auth.handshake.v1"},
		InstanceId:   "inst-win",
	}
	proof, err := m.signOwnerProof(health, ownerScopeBitGrantsRead)
	if err != nil {
		t.Fatalf("signOwnerProof failed with retained DELETE handle: %v", err)
	}
	if !strings.HasPrefix(proof, "rhp1_") {
		t.Fatalf("unexpected proof prefix: %q", proof)
	}
}
