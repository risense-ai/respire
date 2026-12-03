package main

import (
	"os"
	"path/filepath"
	"regexp"
	"testing"
)

var (
	ps1VersionRe              = regexp.MustCompile(`\$Version\s*=\s*'([^']+)'`)
	shVersionRe               = regexp.MustCompile(`version="\$\{1:-([^}]+)\}"`)
	releaseCandidateVersionRe = regexp.MustCompile(`CANDIDATE_VERSION:[^\r\n']*'([^']+)'`)
)

func TestClient2DefaultVersionConsistency(t *testing.T) {
	if version == "" {
		t.Fatal("version must not be empty")
	}
	ps1, err := os.ReadFile(filepath.Join("scripts", "build.ps1"))
	if err != nil {
		t.Fatal(err)
	}
	ps1Match := ps1VersionRe.FindSubmatch(ps1)
	if len(ps1Match) < 2 || string(ps1Match[1]) != version {
		got := ""
		if len(ps1Match) >= 2 {
			got = string(ps1Match[1])
		}
		t.Fatalf("build.ps1 default version %q != main.go version %q", got, version)
	}
	sh, err := os.ReadFile(filepath.Join("scripts", "build.sh"))
	if err != nil {
		t.Fatal(err)
	}
	shMatch := shVersionRe.FindSubmatch(sh)
	if len(shMatch) < 2 || string(shMatch[1]) != version {
		got := ""
		if len(shMatch) >= 2 {
			got = string(shMatch[1])
		}
		t.Fatalf("build.sh default version %q != main.go version %q", got, version)
	}
	releaseYml, err := os.ReadFile(filepath.Join("..", "..", ".github", "workflows", "release.yml"))
	if err != nil {
		t.Fatal(err)
	}
	candidateMatches := releaseCandidateVersionRe.FindAllSubmatch(releaseYml, -1)
	if len(candidateMatches) < 4 {
		t.Fatalf("expected at least 4 CANDIDATE_VERSION fallbacks in release.yml, got %d", len(candidateMatches))
	}
	for i, match := range candidateMatches {
		if len(match) < 2 || string(match[1]) != version {
			t.Fatalf("release.yml CANDIDATE_VERSION fallback #%d %q != main.go version %q", i+1, string(match[1]), version)
		}
	}
}
