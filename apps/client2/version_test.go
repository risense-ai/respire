package main

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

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
