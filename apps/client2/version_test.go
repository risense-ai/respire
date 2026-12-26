package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"respire-client2/internal/host"
)

func TestReleaseSmokeHeadlessActionsRemainSupported(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "client2", "preferences.json")
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	want := []byte(`{"theme":"dark","language":"en"}`)
	if err := os.WriteFile(path, want, 0600); err != nil {
		t.Fatal(err)
	}
	checkPreferences := func(t *testing.T) {
		t.Helper()
		got, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got, want) {
			t.Fatalf("preferences changed: got %q, want %q", got, want)
		}
	}
	t.Setenv("RSRS_DATA_DIR", dir)
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	checkPreferences(t)

	pattern := regexp.MustCompile(`['"]--headless['"]\s*,\s*['"]([^'"]+)['"]`)
	for _, script := range []string{"check-native-desktop-package.mjs", "check-native-desktop-installer.ps1"} {
		body, err := os.ReadFile(filepath.Join("scripts", script))
		if err != nil {
			t.Fatal(err)
		}
		matches := pattern.FindAllSubmatch(body, -1)
		if len(matches) == 0 {
			t.Errorf("%s contains no headless actions", script)
		}
		for _, match := range matches {
			action := string(match[1])
			t.Run(script+"/"+action, func(t *testing.T) {
				defer checkPreferences(t)
				result, err := runHeadlessAction(m, action)
				if err != nil {
					t.Fatal(err)
				}
				data, err := json.Marshal(result)
				if err != nil {
					t.Fatal(err)
				}
				if action == "bootstrap-status" {
					var status struct {
						Target string `json:"target"`
					}
					if err := json.Unmarshal(data, &status); err != nil {
						t.Fatal(err)
					}
					if strings.TrimSpace(status.Target) == "" {
						t.Error("missing native runtime target")
					}
				}
			})
		}
	}
}

func TestClient2DefaultVersionConsistency(t *testing.T) {
	semver := regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-dev\.(0|[1-9][0-9]*))?$`)
	source, err := os.ReadFile("main.go")
	if err != nil {
		t.Fatal(err)
	}
	declarations := regexp.MustCompile(`(?m)^var version = "([^"]+)"\r?$`).FindAllSubmatch(source, -1)
	if len(declarations) != 1 || !semver.Match(declarations[0][1]) {
		t.Fatal("main.go must declare exactly one valid stable or dev semantic version")
	}
	if string(declarations[0][1]) != version {
		t.Fatal("compiled version differs from main.go")
	}
	for _, name := range []string{"build.ps1", "build.sh"} {
		body, err := os.ReadFile(filepath.Join("scripts", name))
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(body), "2.0.0-") {
			t.Errorf("%s contains a hardcoded version", name)
		}
		if !strings.Contains(string(body), "main.go") {
			t.Errorf("%s must derive its default version from main.go", name)
		}
	}
	body, err := os.ReadFile(filepath.Join("..", "..", ".github", "workflows", "release.yml"))
	if err != nil {
		t.Fatal(err)
	}
	workflow := string(body)
	if strings.Contains(workflow, "2.0.0-dev.") {
		t.Error("release.yml contains a hardcoded dev version fallback")
	}
	for _, path := range []string{"apps/runtime/runtime/Cargo.toml", "apps/client2/main.go"} {
		if !strings.Contains(workflow, path) {
			t.Errorf("release.yml must resolve versions from %s", path)
		}
	}
	for expression, count := range map[string]int{
		"RUNTIME_COMPONENT_TAG: ${{ needs.tag-plan.outputs.tag }}": 2,
		"CANDIDATE_VERSION: ${{ needs.tag-plan.outputs.version }}": 4,
		"RUNTIME_COMPONENT_TAG=runtime-v":                          2,
		"CANDIDATE_VERSION=":                                       4,
	} {
		if got := strings.Count(workflow, expression); got != count {
			t.Errorf("release.yml: expected %d occurrences of %q, got %d", count, expression, got)
		}
	}
}
