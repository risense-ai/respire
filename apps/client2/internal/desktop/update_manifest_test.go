package desktop

import "testing"

func TestArtifactURLs(t *testing.T) {
	monorepo := "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0-dev.32/respire-windows-amd64.exe"
	item := manifestArtifact{Filename: "respire-windows-amd64.exe", URL: monorepo, Size: 1, SHA256: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}
	urls, err := artifactURLs(item, "2.0.0-dev.32", "respire-windows-amd64.exe")
	if err != nil || len(urls) != 2 || urls[1] != monorepo {
		t.Fatalf("artifactURLs(monorepo) = %q, %v", urls, err)
	}
	legacy := "https://github.com/risense-ai/respire-client2/releases/download/v0.2.9/respire-windows-amd64.exe"
	item.URL = legacy
	urls, err = artifactURLs(item, "0.2.9", "respire-windows-amd64.exe")
	if err != nil || len(urls) != 2 || urls[1] != legacy {
		t.Fatalf("artifactURLs(legacy) = %q, %v", urls, err)
	}
	item.URL = "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0-dev.32/other.exe"
	if _, err = artifactURLs(item, "2.0.0-dev.32", "respire-windows-amd64.exe"); err == nil {
		t.Fatal("artifactURLs() accepted a foreign artifact URL")
	}
}
