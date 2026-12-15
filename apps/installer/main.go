package main

import (
	"context"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"time"
)

var installerVersion = "0.1.0-dev"

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintf(os.Stderr, "respire-installer: %v\n", err)
		os.Exit(1)
	}
}

func run(args []string) error {
	fs := flag.NewFlagSet("respire-installer", flag.ContinueOnError)
	manifestURL := fs.String("manifest-url", defaultManifestURL, "Authoritative installer-manifest.json URL")
	manifestFile := fs.String("manifest-file", "", "Local installer-manifest.json file path")
	installDir := fs.String("install-dir", "", "Override target installation directory")
	appsDir := fs.String("applications-dir", "", "Override Linux .desktop applications directory")
	shortcutsDir := fs.String("shortcuts-dir", "", "Override Windows Start Menu shortcuts directory")
	silent := fs.Bool("silent", false, "Run without interactive progress UI")
	noLaunch := fs.Bool("no-launch", false, "Do not launch Respire after installation")
	noShortcuts := fs.Bool("no-shortcuts", false, "Do not create desktop or Start Menu shortcuts")
	skipRegistry := fs.Bool("skip-registry", false, "Skip Windows Uninstall registry registration")
	uninstall := fs.Bool("uninstall", false, "Uninstall Respire application binaries without touching ~/.rsrs")
	allowHTTP := fs.Bool("allow-insecure-local", false, "Allow http://127.0.0.1 or http://localhost for local tests")
	showVersion := fs.Bool("version", false, "Print installer version and exit")
	if err := fs.Parse(args); err != nil {
		return err
	}

	if *showVersion {
		fmt.Println(installerVersion)
		return nil
	}

	opts := InstallOptions{
		InstallDir:      *installDir,
		ApplicationsDir: *appsDir,
		ShortcutsDir:    *shortcutsDir,
		NoLaunch:        *noLaunch,
		NoShortcuts:     *noShortcuts,
		SkipRegistry:    *skipRegistry || (!*uninstall && *installDir != ""),
	}
	if *uninstall {
		return UninstallApp(opts)
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	ui := NewProgressUI(*silent, cancel)
	defer ui.Close()

	osName, arch, err := DetectPlatform()
	if err != nil {
		return err
	}

	allowInsecureLocal := *allowHTTP || os.Getenv("RSRS_INSTALLER_ALLOW_HTTP") == "1"
	client := NewHTTPClient(allowInsecureLocal)

	ui.SetStatus(fmt.Sprintf("Fetching manifest for %s-%s...", osName, arch))
	var manifest *Manifest
	if *manifestFile != "" {
		manifest, err = LoadManifestFile(*manifestFile, allowInsecureLocal)
	} else {
		fctx, fcancel := context.WithTimeout(ctx, 15*time.Second)
		manifest, err = FetchManifest(fctx, client, *manifestURL, allowInsecureLocal)
		fcancel()
	}
	if err != nil {
		return err
	}

	target, targetKey, err := manifest.SelectTarget(osName, arch)
	if err != nil {
		return err
	}
	opts.Version = manifest.Version

	tmpDir, err := os.MkdirTemp("", "respire-install-*")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmpDir)

	payloadPath := filepath.Join(tmpDir, "payload.part")
	candidates := BuildCandidates(target.URL, manifest.Mirrors, allowInsecureLocal)

	ui.SetStatus(fmt.Sprintf("Downloading Respire %s (%s)...", manifest.Version, targetKey))
	winner, err := DownloadVerified(ctx, client, candidates, target.Size, target.SHA256, payloadPath, DownloadOptions{
		Progress: func(downloaded, total int64) {
			if total > 0 {
				ui.SetProgress(int((downloaded * 100) / total))
			}
		},
	})
	if err != nil {
		return err
	}

	ui.SetStatus("Installing Respire...")
	ui.SetProgress(100)
	res, err := InstallPayload(payloadPath, opts)
	if err != nil {
		return err
	}
	if !winner.Origin && winner.Prefix != "" {
		if dataDir, derr := DefaultDataDir(); derr == nil {
			if perr := PersistMirrorPreference(dataDir, winner.Prefix, allowInsecureLocal); perr != nil {
				fmt.Fprintf(os.Stderr, "respire-installer: warning: unable to save mirror preference: %v\n", perr)
			}
		}
	}

	if !*noLaunch && !*silent {
		_ = LaunchInstalled(res)
	}
	ui.SetStatus("Installation complete.")
	return nil
}
