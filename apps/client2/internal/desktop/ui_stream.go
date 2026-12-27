package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"sync"
	"time"

	"respire-client2/internal/host"
)

type uiStreamHub struct {
	mu           sync.Mutex
	subs         map[chan []byte]struct{}
	wake         chan struct{}
	running      bool
	lastJSON     string
	lastGoodConn bool
	missCount    int
}

func (u *uiStreamHub) subscribe() (chan []byte, func()) {
	ch := make(chan []byte, 4)
	u.mu.Lock()
	if u.subs == nil {
		u.subs = map[chan []byte]struct{}{}
	}
	if u.wake == nil {
		u.wake = make(chan struct{}, 1)
	}
	u.subs[ch] = struct{}{}
	last := u.lastJSON
	u.mu.Unlock()
	if last != "" {
		select {
		case ch <- []byte(last):
		default:
		}
	}
	return ch, func() {
		u.mu.Lock()
		delete(u.subs, ch)
		u.mu.Unlock()
	}
}

func (u *uiStreamHub) hasSubscribers() bool {
	u.mu.Lock()
	defer u.mu.Unlock()
	return len(u.subs) > 0
}

func (u *uiStreamHub) broadcast(payload []byte) bool {
	next := string(payload)
	u.mu.Lock()
	if next == u.lastJSON {
		u.mu.Unlock()
		return false
	}
	u.lastJSON = next
	for ch := range u.subs {
		select {
		case ch <- payload:
		default:
			select {
			case <-ch:
			default:
			}
			select {
			case ch <- payload:
			default:
			}
		}
	}
	u.mu.Unlock()
	return true
}

func (d *desktop) notifyUIStream() {
	d.uiHub.mu.Lock()
	if d.uiHub.wake == nil {
		d.uiHub.wake = make(chan struct{}, 1)
	}
	wake := d.uiHub.wake
	d.uiHub.mu.Unlock()
	select {
	case wake <- struct{}{}:
	default:
	}
}

func (d *desktop) buildStateSnapshot(ctx context.Context) (map[string]any, error) {
	hCtx, cancel := context.WithTimeout(ctx, 2*time.Second)
	h, body, healthErr := d.m.DashboardHealth(hCtx)
	cancel()
	auto, autoErr := d.isAutostartEnabled()
	info, readErr := d.m.Installed()
	if readErr != nil && !errors.Is(readErr, os.ErrNotExist) {
		return nil, readErr
	}
	var external *host.ExternalRuntime
	if errors.Is(readErr, os.ErrNotExist) {
		eCtx, eCancel := context.WithTimeout(ctx, 2*time.Second)
		externalItem, externalErr := d.m.External(eCtx)
		eCancel()
		if externalErr == nil {
			external = &externalItem
		}
	}
	d.mu.Lock()
	latest, notes, source, clientErr, theme, updateCancel := d.clientVersion, d.clientNotes, d.clientSource, d.clientError, d.resolvedTheme, d.updateCancel
	d.mu.Unlock()
	connected := healthErr == nil
	state := map[string]any{
		"lan":             d.m.LanState(ctx, h, healthErr),
		"probedCombos":    d.modelsHub.list(modelScopeKey(h)),
		"updates":         d.updates.current(d.activeUpdateChannel()),
		"version":         version,
		"platform":        host.Platform(),
		"endpoint":        d.m.Endpoint,
		"root":            d.m.Root,
		"defaultModel":    host.DefaultModelID,
		"theme":           theme,
		"preferences":     d.m.Preferences(),
		"autostart":       auto,
		"proxy":           d.m.ProxyInfo(),
		"task":            d.m.TaskSnapshot(),
		"connected":       connected,
		"managed":         connected && d.m.Owns(h.Exe),
		"installed":       info,
		"bootstrap":       d.m.BootstrapStatus(ctx),
		"externalRuntime": external,
		"health":          body,
		"clientUpdate": map[string]any{
			"state":       updaterState(d),
			"latest":      latest,
			"notes":       notes,
			"source":      source,
			"error":       clientErr,
			"cancellable": updateCancel != nil,
		},
	}
	if !connected {
		state["connectionError"] = healthErr.Error()
		if host.IsUnavailable(healthErr) {
			if hasToken, sessionErr := d.m.LocalSessionHasToken(); sessionErr == nil {
				state["localSessionHasToken"] = hasToken
			} else {
				state["localSessionError"] = sessionErr.Error()
			}
		}
	} else {
		state["engine"] = d.m.EngineSnapshot(h.InstallationRoot, h.Exe)
	}
	if autoErr != nil {
		state["autostartError"] = autoErr.Error()
	}
	if address, addressErr := d.m.DeviceServerAddress(); addressErr != nil {
		state["serverAddressError"] = addressErr.Error()
	} else {
		state["serverAddress"] = address
	}
	d.telemetry.observeState(state)
	d.telemetry.observeRuntimeHealth(d, state)
	return state, nil
}

func updaterState(d *desktop) any {
	if d.app == nil || d.app.Updater == nil {
		return "idle"
	}
	return d.app.Updater.State()
}

func (d *desktop) shouldDebounceDisconnect(connected bool) bool {
	d.uiHub.mu.Lock()
	defer d.uiHub.mu.Unlock()
	if connected {
		d.uiHub.lastGoodConn = true
		d.uiHub.missCount = 0
		return false
	}
	if d.uiHub.lastGoodConn && d.uiHub.missCount == 0 {
		d.uiHub.missCount = 1
		return true
	}
	d.uiHub.lastGoodConn = false
	d.uiHub.missCount = 0
	return false
}

func (d *desktop) buildUIPayload(ctx context.Context) ([]byte, bool) {
	state, err := d.buildStateSnapshot(ctx)
	if err != nil {
		return nil, false
	}
	connected, _ := state["connected"].(bool)
	if d.shouldDebounceDisconnect(connected) {
		return nil, false
	}
	var status any
	statusError := ""
	statusScope := ""
	if connected {
		if h, ok := state["health"].(map[string]any); ok {
			statusScope = fmt.Sprintf("%v|%v", h["account_id"], h["instance_id"])
		}
		sCtx, cancel := context.WithTimeout(ctx, 4*time.Second)
		telemetryScope := d.telemetry.scopeToken()
		s, err := d.m.RuntimeStatus(sCtx)
		cancel()
		if err != nil {
			statusError = err.Error()
		} else {
			status = s
			d.telemetry.observeStatus(s, telemetryScope)
		}
	} else if ce, ok := state["connectionError"].(string); ok {
		statusError = ce
	}
	payload := map[string]any{
		"desktop":      state,
		"status":       status,
		"statusScope":  statusScope,
		"statusError":  statusError,
		"integrations": d.buildIntegrationsState(ctx),
	}
	b, err := json.Marshal(scrubDesktopResult(payload))
	if err != nil {
		return nil, false
	}
	return b, true
}

func (d *desktop) ensureUIStreamLoop() {
	d.uiHub.mu.Lock()
	if d.uiHub.running {
		d.uiHub.mu.Unlock()
		return
	}
	d.uiHub.running = true
	if d.uiHub.wake == nil {
		d.uiHub.wake = make(chan struct{}, 1)
	}
	wake := d.uiHub.wake
	d.uiHub.mu.Unlock()

	go func() {
		ticker := time.NewTicker(2500 * time.Millisecond)
		defer ticker.Stop()
		for {
			d.uiHub.mu.Lock()
			empty := len(d.uiHub.subs) == 0
			if empty {
				d.uiHub.running = false
			}
			d.uiHub.mu.Unlock()
			if empty {
				return
			}
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			if payload, ok := d.buildUIPayload(ctx); ok {
				d.uiHub.broadcast(payload)
			}
			cancel()
			select {
			case <-d.closing:
				d.uiHub.mu.Lock()
				d.uiHub.running = false
				d.uiHub.mu.Unlock()
				return
			case <-wake:
			case <-ticker.C:
			}
		}
	}()
}

func (d *desktop) uiStreamRoute(w http.ResponseWriter, r *http.Request) bool {
	if r.Method != http.MethodGet || r.URL.Path != "/api/ui-stream" {
		return false
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Connection", "keep-alive")
	controller := http.NewResponseController(w)
	if err := controller.SetWriteDeadline(time.Now().Add(24 * time.Hour)); err != nil {
		w.WriteHeader(http.StatusNotImplemented)
		return true
	}
	defer controller.SetWriteDeadline(time.Time{})
	ch, unsub := d.uiHub.subscribe()
	defer unsub()
	d.ensureUIStreamLoop()
	d.notifyUIStream()

	keepalive := time.NewTicker(15 * time.Second)
	defer keepalive.Stop()
	for {
		select {
		case <-r.Context().Done():
			return true
		case <-d.closing:
			return true
		case data := <-ch:
			if _, err := fmt.Fprintf(w, "event: ui-state\ndata: %s\n\n", data); err != nil {
				return true
			}
			if err := controller.Flush(); err != nil {
				return true
			}
		case <-keepalive.C:
			if _, err := fmt.Fprint(w, ": keepalive\n\n"); err != nil {
				return true
			}
			if err := controller.Flush(); err != nil {
				return true
			}
		}
	}
}
