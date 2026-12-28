package host

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

// Legacy-only projection for the copied test executable, never host admission.
func startupProfileAccount(profile string) (string, error) {
	raw, err := readCredentialConfig(filepath.Join(profile, "session.json"), controlFrameLimit)
	if errors.Is(err, os.ErrNotExist) {
		return controlDigest([]byte(profile)), nil
	}
	if err != nil {
		return "", err
	}
	defer clear(raw)
	var fields map[string]json.RawMessage
	if json.Unmarshal(raw, &fields) != nil || fields == nil {
		return "", errors.New("Invalid startup session object")
	}
	if value, present := fields["user"]; present {
		var user *string
		if json.Unmarshal(value, &user) != nil || user == nil {
			return "", errors.New("Invalid startup session user")
		}
		if *user != "" {
			return controlDigest([]byte(*user)), nil
		}
	}
	return controlDigest([]byte(profile)), nil
}

// Only the copied synthetic test executable uses this session projection.
// Production queries the pinned native Runtime's verified library authority.
func profileIdentityFixture() int {
	var request startupAcquire
	if readStartupFrame(os.Stdin, &request) != nil {
		return 2
	}
	birth, err := hostControlBirth(context.Background())
	if err != nil {
		return 3
	}
	account, err := startupProfileAccount(request.Profile)
	if err != nil {
		return 4
	}
	held := runtimeProfileIdentity{1, request.InstallationRoot,
		request.Profile, account, uint32(os.Getpid()), birth}
	mode := os.Getenv("RESPIRE_TEST_PROFILE_IDENTITY")
	if err := writeJSON(filepath.Join(request.InstallationRoot, "fixture-profile-identity.json"),
		map[string]int{"pid": os.Getpid()}); err != nil {
		return 8
	}
	if mode == "wait" {
		for {
			if _, err := os.Stat(filepath.Join(request.InstallationRoot, "fixture-profile-release")); err == nil {
				break
			}
			time.Sleep(10 * time.Millisecond)
		}
	}
	switch mode {
	case "schema":
		held.SchemaVersion++
	case "pid":
		held.HelperPID++
	case "birth":
		held.HelperBirth = "wrong"
	case "root":
		held.InstallationRoot = filepath.Dir(request.InstallationRoot)
	case "profile":
		held.Profile = filepath.Join(request.Profile, "other")
	case "account":
		held.AccountID = "invalid"
	}
	if writeStartupFrame(os.Stdout, held) != nil {
		return 6
	}
	if mode == "suffix" {
		os.Stdout.Write([]byte{0})
	}
	if mode == "exit" {
		return 7
	}
	return 0
}

func TestRuntimeProfileIdentityTransport(t *testing.T) {
	m := standaloneTestManager(t)
	info := standaloneTestSelection(t, m)
	for _, mode := range []string{"ok", "schema", "pid", "birth", "root", "profile", "account", "suffix", "exit"} {
		t.Run(mode, func(t *testing.T) {
			t.Setenv("RESPIRE_TEST_PROFILE_IDENTITY", mode)
			image := filepath.Join(m.runtimeDir(info.Version), runtimeBinary())
			result, err := m.runtimeProfileAccount(startupTestContext(t), image, info.SHA256, m.DataRoot, m.DataRoot)
			if mode == "ok" {
				if err != nil || result != controlDigest([]byte(m.DataRoot)) {
					t.Fatalf("identity read: %s, %v", result, err)
				}
			} else if err == nil || result != "" {
				t.Fatalf("invalid %s admitted: %s, %v", mode, result, err)
			}
		})
	}
}
