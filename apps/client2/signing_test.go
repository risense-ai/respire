package main

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

// The macOS artifacts must keep a single signing path: the helper script owns
// Developer ID signing and notarization so the two build scripts cannot drift,
// and the release workflow must import and remove the credentials around the
// native macOS builds.
func TestMacOSBuildScriptsShareTheSigningHelper(t *testing.T) {
	for _, name := range []string{"build.sh", "build-dmg.sh"} {
		body, err := os.ReadFile(filepath.Join("scripts", name))
		if err != nil {
			t.Fatal(err)
		}
		text := string(body)
		if !strings.Contains(text, "source scripts/macos-signing.sh") {
			t.Errorf("%s must source scripts/macos-signing.sh", name)
		}
		if !strings.Contains(text, "codesign --verify --deep --strict") {
			t.Errorf("%s must verify the sealed bundle", name)
		}
	}
	helper, err := os.ReadFile(filepath.Join("scripts", "macos-signing.sh"))
	if err != nil {
		t.Fatal(err)
	}
	text := string(helper)
	for _, required := range []string{
		"Developer ID Application: ",
		"--options runtime",
		"--timestamp",
		"xcrun notarytool submit",
		"xcrun stapler staple",
		"security create-keychain",
		"security set-key-partition-list",
		"DeveloperIDCA-G2.cer",
	} {
		if !strings.Contains(text, required) {
			t.Errorf("macos-signing.sh is missing %q", required)
		}
	}
	if !strings.Contains(text, "codesign --force --deep --sign -") {
		t.Error("macos-signing.sh must keep the ad-hoc fallback for unsigned local builds")
	}
	if !strings.Contains(text, "macos_signing_available") {
		t.Error("macos-signing.sh must gate its Developer ID path on a resolved identity")
	}
}

func TestReleaseWorkflowImportsMacOSSigningCredentials(t *testing.T) {
	body, err := os.ReadFile(filepath.Join("..", "..", ".github", "workflows", "release.yml"))
	if err != nil {
		t.Fatal(err)
	}
	workflow := string(body)
	prepare := regexp.MustCompile(`(?m)^\s*run: bash apps/client2/scripts/macos-signing\.sh prepare$`)
	cleanup := regexp.MustCompile(`(?m)^\s*run: bash apps/client2/scripts/macos-signing\.sh cleanup$`)
	if matches := prepare.FindAllString(workflow, -1); len(matches) != 2 {
		t.Errorf("release.yml must prepare macOS signing credentials twice (Client2 + bootstrap installer), found %d", len(matches))
	}
	if matches := cleanup.FindAllString(workflow, -1); len(matches) != 2 {
		t.Errorf("release.yml must remove macOS signing credentials twice (Client2 + bootstrap installer), found %d", len(matches))
	}
	if !strings.Contains(workflow, "if: matrix.platform == 'darwin' && github.event_name != 'pull_request'") {
		t.Error("pull-request dry runs must not import Apple Developer credentials")
	}
	if !strings.Contains(workflow, "if: always() && matrix.platform == 'darwin'") {
		t.Error("the credential cleanup step must run even when the build fails")
	}
	for _, secret := range []string{
		"APPLE_CERTIFICATE_P12",
		"APPLE_CERTIFICATE_PASSWORD",
		"APPLE_API_KEY_P8",
		"APPLE_API_KEY_ID",
		"APPLE_API_ISSUER_ID",
	} {
		if !strings.Contains(workflow, "secrets."+secret) {
			t.Errorf("release.yml must read secrets.%s", secret)
		}
	}
}
