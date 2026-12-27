package desktop

import "respire-client2/internal/i18n"

import (
	"context"
	"errors"
	"log"
	"os"
	"path/filepath"
	"time"

	"github.com/wailsapp/wails/v3/pkg/updater"
	"respire-client2/internal/host"
)

func (d *desktop) initUpdater() error {
	return d.app.Updater.Init(updater.Config{
		CurrentVersion: version,
		Providers:      []updater.Provider{newReleaseProvider(d.m.HTTPClient, d.m.Preferences, d.m.GitHubDownloadCandidates)},
		Window:         updater.WindowNone,
	})
}

func (d *desktop) refreshClient(parent context.Context) error {
	if !d.updateMu.TryLock() {
		return errors.New(i18n.Message65cc0dd41b56ae4e)
	}
	defer d.updateMu.Unlock()
	channel := d.activeUpdateChannel()
	if d.app.Updater.State() == updater.StateReady {
		d.mu.Lock()
		source := d.clientSource
		pending := d.clientVersion != ""
		d.mu.Unlock()
		if source == channel && pending {
			return nil
		}
		return errors.New("staged update belongs to a different channel")
	}
	ctx, cancel := context.WithTimeout(parent, 10*time.Minute)
	d.mu.Lock()
	d.updateCancel = cancel
	d.mu.Unlock()
	defer func() {
		d.mu.Lock()
		d.updateCancel = nil
		d.mu.Unlock()
		cancel()
	}()
	r, err := d.app.Updater.Check(ctx)
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.activeUpdateChannel() != channel || errors.Is(ctx.Err(), context.Canceled) {
		return context.Canceled
	}
	if err == nil && r == nil {
		d.clientVersion, d.clientNotes, d.clientSource = "", "", channel
		d.clientRelease = nil
	}
	if err == nil && r != nil {
		d.clientVersion, d.clientNotes, d.clientSource = r.Version, r.Notes, r.Channel
		d.clientRelease = r
	}
	d.clientError = ""
	if errors.Is(err, context.Canceled) {
		err = errors.New(i18n.Messageae5009c1eee90a0b)
	}
	if err != nil {
		d.clientError = err.Error()
	}
	return err
}

// cancelUpdate unblocks a running Check/Download without replacing its lock owner.
func (d *desktop) cancelUpdate() error {
	d.mu.Lock()
	cancel := d.updateCancel
	d.mu.Unlock()
	if cancel == nil {
		return errors.New(i18n.Message832b98589fb131fd)
	}
	cancel()
	return nil
}

func (d *desktop) canRestartClient() bool {
	return exeDirWritable() && !d.m.HasActiveOperations() && !d.m.TaskSnapshot().Busy
}

// clientRestartBlocked explains why an in-place client update cannot restart
// right now; ” means allowed. The unwritable-directory case (per-machine
// installs under Program Files) defers to the setup.exe upgrade path.
func (d *desktop) clientRestartBlocked() error {
	if !exeDirWritable() {
		return errors.New(i18n.Message6484784d94a61324)
	}
	if d.m.HasActiveOperations() || d.m.TaskSnapshot().Busy {
		return errors.New(i18n.Message5d9c55169fce1f9f)
	}
	return nil
}

// exeDirWritable probes whether the running executable's directory accepts
// writes via a temporary file. Var-backed so tests can stub it.
var exeDirWritable = func() bool {
	exe, err := os.Executable()
	if err != nil {
		return false
	}
	return dirWritable(filepath.Dir(exe))
}

// dirWritable reports whether dir accepts a create-and-delete probe.
func dirWritable(dir string) bool {
	probe, err := os.CreateTemp(dir, ".respire-update-probe-*")
	if err != nil {
		return false
	}
	name := probe.Name()
	if err := probe.Close(); err != nil {
		os.Remove(name)
		return false
	}
	os.Remove(name)
	return true
}

func (d *desktop) savePreferences(p host.Preferences) error {
	if p.TelemetryEnabled && !d.m.Preferences().TelemetryEnabled {
		if err := d.telemetry.disableAndPurge(d); err != nil {
			return err
		}
	}
	languageChanged := p.Language != d.m.Preferences().Language
	prevChannel := d.m.Preferences().ClientChannel
	if err := d.m.SavePreferences(p); err != nil {
		return err
	}
	if channel := d.m.Preferences().ClientChannel; channel != prevChannel {
		d.mu.Lock()
		cancel := d.updateCancel
		d.clientVersion, d.clientNotes, d.clientError = "", "", ""
		d.clientSource = channel
		d.clientRelease = nil
		d.mu.Unlock()
		if cancel != nil {
			cancel()
		}
	}
	if !p.TelemetryEnabled {
		if err := d.telemetry.disableAndPurge(d); err != nil {
			return err
		}
	}
	if languageChanged && p.Language != "" {
		go func() {
			if err := d.m.SyncCLILanguage(); err != nil {
				log.Printf("CLI language sync: %v", err)
			}
		}()
	}
	d.applyAppearance()
	return nil
}
