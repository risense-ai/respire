package main

import (
	"os"
	"path/filepath"
	"regexp"
	"testing"
)

func TestClient2DefaultVersionConsistency(t *testing.T) {
	if version == "" {
		t.Fatal("version must not be empty")
	}
	ps1, err := os.ReadFile(filepath.Join("scripts", "build.ps1"))
	if err != nil {
		t.Fatal(err)
	}
	ps1Match := regexp.MustCompile(`\$Version\s*=\s*'([^']+)'`).FindSubmatch(ps1)
	if len(ps1Match) < 2 || string(ps1Match[1]) != version {
		t.Fatalf("build.ps1 default version %q != main.go version %q", ps1Match, version)
	}
	sh, err := os.ReadFile(filepath.Join("scripts", "build.sh"))
	if err != nil {
		t.Fatal(err)
	}
	shMatch := regexp.MustCompile(`version="\$\{1:-([^}]+)\}"`).FindSubmatch(sh)
	if len(shMatch) < 2 || string(shMatch[1]) != version {
		t.Fatalf("build.sh default version %q != main.go version %q", shMatch, version)
	}
}
