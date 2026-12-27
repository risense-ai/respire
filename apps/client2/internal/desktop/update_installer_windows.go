package desktop

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"golang.org/x/mod/semver"
	"golang.org/x/sys/windows"
)

const maxInstallerSize = 512 << 20

func installerCacheDir() (string, error) {
	root := os.Getenv("LOCALAPPDATA")
	if root == "" {
		return "", errors.New("LOCALAPPDATA is not set")
	}
	return filepath.Join(root, "Respire", "updates"), nil
}

func installerVersionValid(version string) bool {
	return semver.IsValid("v"+version) && !strings.ContainsAny(version, `/\:`)
}

func downloadWindowsInstaller(ctx context.Context, p releaseProvider, r *updater.Release, dir string) (string, error) {
	if !isWindowsInstallerRelease(r) || !installerVersionValid(r.Version) ||
		(r.Artifact.Arch != "amd64" && r.Artifact.Arch != "arm64") ||
		r.Artifact.Filename != "respire-windows-"+r.Artifact.Arch+"-setup.exe" ||
		r.Artifact.Size <= 0 || r.Artifact.Size > maxInstallerSize ||
		r.Verification == nil || r.Verification.DigestAlgo != "sha256" || len(r.Verification.Digest) != sha256.Size {
		return "", errors.New("Invalid Windows installer release")
	}
	source, ok := r.Metadata["respire.component-url"].(string)
	if !ok || source != "https://github.com/risense-ai/respire/releases/download/client2-v"+r.Version+"/"+r.Artifact.Filename {
		return "", errors.New("Invalid bound Windows installer download")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	name := "respire-windows-" + r.Artifact.Arch + "-setup-" + r.Version + ".exe"
	final := filepath.Join(dir, name)
	part := final + ".part"
	defer os.Remove(part)
	var failures []error
	for _, candidate := range p.downloadCandidates(source) {
		file, err := os.OpenFile(part, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0600)
		if err != nil {
			return "", err
		}
		hash := sha256.New()
		counter := &componentDownloadWriter{dest: io.MultiWriter(file, hash), remaining: r.Artifact.Size}
		err = p.download(ctx, candidate, r.Artifact.Size, counter, func(int64, int64) {})
		if err == nil && (counter.remaining != 0 || subtle.ConstantTimeCompare(hash.Sum(nil), r.Verification.Digest) != 1) {
			err = errors.New("Windows installer size or SHA-256 mismatch")
		}
		if err == nil {
			err = file.Sync()
		}
		closeErr := file.Close()
		if err == nil {
			err = closeErr
		}
		if err == nil {
			if err := os.Rename(part, final); err != nil {
				return "", err
			}
			return final, nil
		}
		failures = append(failures, fmt.Errorf("%s: %w", sourceLabel(candidate), err))
		if ctx.Err() != nil {
			break
		}
	}
	return "", errors.Join(failures...)
}

func launchWindowsInstaller(path string, tray bool) error {
	args := []string{"/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LAUNCHAFTER=1"}
	if tray {
		args = append(args, "/TRAY=1")
	}
	cmd := exec.Command(path, args...)
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.DETACHED_PROCESS | windows.CREATE_NEW_PROCESS_GROUP}
	if err := cmd.Start(); err != nil {
		return err
	}
	return cmd.Process.Release()
}

func installWindowsUpdate(ctx context.Context, p releaseProvider, r *updater.Release, dir string, tray bool, canRestart func() bool, launch func(string, bool) error, quit func()) error {
	path, err := downloadWindowsInstaller(ctx, p, r, dir)
	if err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	if canRestart != nil && !canRestart() {
		return nil
	}
	if err := launch(path, tray); err != nil {
		return err
	}
	quit()
	return nil
}

func (d *desktop) applyWindowsInstaller(parent context.Context, release *updater.Release) error {
	dir, err := installerCacheDir()
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(parent)
	d.mu.Lock()
	d.updateCancel = cancel
	d.mu.Unlock()
	defer func() {
		cancel()
		d.mu.Lock()
		d.updateCancel = nil
		d.mu.Unlock()
	}()
	p := newReleaseProvider(d.m.HTTPClient, d.m.Preferences, d.m.GitHubDownloadCandidates)
	canRestart := func() bool {
		if d.m.HasActiveOperations() || d.m.TaskSnapshot().Busy {
			return false
		}
		d.mu.Lock()
		defer d.mu.Unlock()
		return d.clientVersion != "" && d.clientSource == release.Channel && d.clientRelease == release
	}
	return installWindowsUpdate(ctx, p, release, dir, hasArg("--tray"), canRestart, launchWindowsInstaller, d.quitApp)
}

func cleanupInstallerCache(current string) error {
	dir, err := installerCacheDir()
	if err != nil {
		return err
	}
	return cleanupWindowsInstallers(dir, current)
}

func cleanupWindowsInstallers(dir, current string) error {
	if !installerVersionValid(current) {
		return errors.New("Invalid current version for installer cleanup")
	}
	entries, err := os.ReadDir(dir)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	var failures []error
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		for _, arch := range []string{"amd64", "arm64"} {
			prefix := "respire-windows-" + arch + "-setup-"
			if !strings.HasPrefix(entry.Name(), prefix) {
				continue
			}
			name := strings.TrimPrefix(entry.Name(), prefix)
			part := strings.HasSuffix(name, ".exe.part")
			name = strings.TrimSuffix(name, ".part")
			if !strings.HasSuffix(name, ".exe") {
				continue
			}
			v := strings.TrimSuffix(name, ".exe")
			if installerVersionValid(v) && (part || semver.Compare("v"+v, "v"+current) <= 0) {
				if err := os.Remove(filepath.Join(dir, entry.Name())); err != nil {
					failures = append(failures, err)
				}
			}
		}
	}
	return errors.Join(failures...)
}
