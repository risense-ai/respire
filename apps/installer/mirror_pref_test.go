package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestPersistMirrorPreferenceCreatesAndPreservesFields(t *testing.T) {
	dataDir := filepath.Join(t.TempDir(), ".rsrs")
	if err := PersistMirrorPreference(dataDir, "https://ghfast.top", false); err != nil {
		t.Fatalf("fresh PersistMirrorPreference failed: %v", err)
	}
	raw, err := os.ReadFile(filepath.Join(dataDir, "client.json"))
	if err != nil {
		t.Fatal(err)
	}
	var doc map[string]any
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatal(err)
	}
	if doc["github_mirror"] != "https://ghfast.top/" {
		t.Fatalf("expected normalized github_mirror, got %v", doc["github_mirror"])
	}

	existing := `{
  "allow_lan": true,
  "custom_nested": {
    "k": 42
  }
}
`
	if err := os.WriteFile(filepath.Join(dataDir, "client.json"), []byte(existing), 0600); err != nil {
		t.Fatal(err)
	}
	if err := PersistMirrorPreference(dataDir, "https://gh-proxy.com/", false); err != nil {
		t.Fatalf("additive PersistMirrorPreference failed: %v", err)
	}
	raw2, err := os.ReadFile(filepath.Join(dataDir, "client.json"))
	if err != nil {
		t.Fatal(err)
	}
	var doc2 map[string]any
	if err := json.Unmarshal(raw2, &doc2); err != nil {
		t.Fatal(err)
	}
	if doc2["allow_lan"] != true {
		t.Fatalf("expected allow_lan preserved, got %v", doc2["allow_lan"])
	}
	if doc2["github_mirror"] != "https://gh-proxy.com/" {
		t.Fatalf("expected updated github_mirror, got %v", doc2["github_mirror"])
	}
	if _, ok := doc2["custom_nested"].(map[string]any); !ok {
		t.Fatalf("expected custom_nested preserved, got %v", doc2["custom_nested"])
	}
}

func TestPersistMirrorPreferenceFailsClosedOnCorruptConfig(t *testing.T) {
	dataDir := filepath.Join(t.TempDir(), ".rsrs")
	if err := os.MkdirAll(dataDir, 0700); err != nil {
		t.Fatal(err)
	}
	clientPath := filepath.Join(dataDir, "client.json")

	for _, bad := range []string{"{not-json", "[1,2,3]", "null"} {
		if err := os.WriteFile(clientPath, []byte(bad), 0600); err != nil {
			t.Fatal(err)
		}
		if err := PersistMirrorPreference(dataDir, "https://ghfast.top/", false); err == nil {
			t.Fatalf("expected error for %q", bad)
		}
		got, err := os.ReadFile(clientPath)
		if err != nil || string(got) != bad {
			t.Fatalf("expected corrupt file untouched (%q), got %q err=%v", bad, string(got), err)
		}
	}

	if err := PersistMirrorPreference(dataDir, "http://insecure.example.com/", false); err == nil {
		t.Fatal("expected insecure http mirror to be rejected")
	}

	// Oversized input file
	oversized := `{"pad":"` + strings.Repeat("a", int(maxClientConfigBytes)) + `"}`
	if err := os.WriteFile(clientPath, []byte(oversized), 0600); err != nil {
		t.Fatal(err)
	}
	if err := PersistMirrorPreference(dataDir, "https://ghfast.top/", false); err == nil {
		t.Fatal("expected oversized client.json input to fail")
	}
	if got, err := os.ReadFile(clientPath); err != nil || string(got) != oversized {
		t.Fatal("expected oversized client.json untouched")
	}

	// Valid compact input just under 1 MiB whose indented output exceeds 1 MiB
	nearLimit := `{"pad":"` + strings.Repeat("b", int(maxClientConfigBytes)-30) + `"}`
	if err := os.WriteFile(clientPath, []byte(nearLimit), 0600); err != nil {
		t.Fatal(err)
	}
	if err := PersistMirrorPreference(dataDir, "https://ghfast.top/", false); err == nil {
		t.Fatal("expected oversized serialized output to fail")
	}
	if got, err := os.ReadFile(clientPath); err != nil || string(got) != nearLimit {
		t.Fatal("expected near-limit client.json untouched")
	}

	// Symlink rejection (best-effort on Windows without Developer Mode)
	linkTarget := filepath.Join(t.TempDir(), "real.json")
	_ = os.WriteFile(linkTarget, []byte(`{}`), 0600)
	_ = os.Remove(clientPath)
	if err := os.Symlink(linkTarget, clientPath); err == nil {
		if err := PersistMirrorPreference(dataDir, "https://ghfast.top/", false); err == nil {
			t.Fatal("expected symlink client.json to be rejected")
		}
	}
}
