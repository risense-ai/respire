package host

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func realRuntimePackage(image, version, metadata string) (RuntimeMetadata, error) {
	if !filepath.IsAbs(image) || !filepath.IsAbs(metadata) || !validVersion(version) {
		return RuntimeMetadata{}, errors.New("real Runtime requires an absolute packaged image, metadata and exact build version")
	}
	raw, err := os.ReadFile(metadata)
	if err != nil {
		return RuntimeMetadata{}, err
	}
	meta, err := NormalizeRuntimeMetadata(raw)
	if err != nil {
		return RuntimeMetadata{}, err
	}
	target, err := runtimeTarget()
	if err != nil {
		return RuntimeMetadata{}, err
	}
	if err := CheckRuntimeMetadata(meta, "v"+version, target); err != nil {
		return RuntimeMetadata{}, err
	}
	if filepath.Base(image) != meta.Binary {
		return RuntimeMetadata{}, errors.New("real Runtime image must be the declared package image")
	}
	return meta, nil
}

func TestRealRuntimePackageLayout(t *testing.T) {
	target, err := runtimeTarget()
	if err != nil {
		t.Fatal(err)
	}
	source := t.TempDir()
	hash := buildRuntimeTree(t, source, target)
	name := "libonnxruntime.so.1"
	sidecar := filepath.Join(source, name)
	content := []byte("declared synthetic native resource")
	if err := os.WriteFile(sidecar, content, 0600); err != nil {
		t.Fatal(err)
	}
	sidecarHash, err := fileHash(sidecar)
	if err != nil {
		t.Fatal(err)
	}
	core := map[string]any{"schema_version": 1, "target": target,
		"files": []map[string]string{{"path": name, "sha256": sidecarHash}}}
	raw, err := json.Marshal(core)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(source, "core-runtime.json"), raw, 0600); err != nil {
		t.Fatal(err)
	}
	meta := RuntimeMetadata{Schema: 2, RuntimeVersion: "2.0.5-dev.1", Tag: "v2.0.5-dev.1", Target: target,
		ArchiveFile: runtimeArchive(target), ArchiveHash: strings.Repeat("0", 64),
		Binary: "rsrs-runtime-" + target + binaryExtension(), BinaryHash: hash}
	raw, err = fixtureReleaseJSON(t, source, meta)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(filepath.Join(source, "rsrs-runtime-"+target), filepath.Join(source, meta.Binary)); err != nil {
		t.Fatal(err)
	}
	var fields map[string]any
	if err := json.Unmarshal(raw, &fields); err != nil {
		t.Fatal(err)
	}
	fields["files"] = append(fields["files"].([]any), map[string]any{
		"path": name, "size": len(content), "sha256": sidecarHash})
	raw, err = json.Marshal(fields)
	if err != nil {
		t.Fatal(err)
	}
	metadata := filepath.Join(t.TempDir(), "runtime-build-"+target+".json")
	if err := os.WriteFile(metadata, raw, 0600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("RESPIRE_TEST_REAL_RUNTIME", filepath.Join(source, meta.Binary))
	t.Setenv("RESPIRE_TEST_REAL_RUNTIME_VERSION", meta.RuntimeVersion)
	t.Setenv("RESPIRE_TEST_REAL_RUNTIME_METADATA", metadata)
	m, info := realRuntimeManager(t)
	installedHash, err := fileHash(filepath.Join(m.runtimeDir(info.Version), name))
	if err != nil || installedHash != sidecarHash {
		t.Fatalf("real-Runtime fixture dropped or changed the declared native resource: %v", err)
	}
	meta, err = realRuntimePackage(filepath.Join(source, meta.Binary), meta.RuntimeVersion, metadata)
	if err != nil {
		t.Fatal(err)
	}
	receipt, err := runtimeReceipt(meta)
	if err != nil {
		t.Fatal(err)
	}
	if err := copyReleaseTree(source, t.TempDir(), receipt); err != nil {
		t.Fatalf("declared package layout failed installation: %v", err)
	}
	if err := os.Remove(sidecar); err != nil {
		t.Fatal(err)
	}
	if err := copyReleaseTree(source, t.TempDir(), receipt); err == nil {
		t.Fatal("image without its declared native resource was admitted")
	}
	if err := os.WriteFile(sidecar, []byte("tampered"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := copyReleaseTree(source, t.TempDir(), receipt); err == nil {
		t.Fatal("tampered native resource was admitted")
	}
}
