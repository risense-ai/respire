package desktop

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"runtime"
	"sort"
	"time"

	"respire-client2/internal/host"
)

type telemetryConfig struct {
	Theme             string `json:"theme"`
	Language          string `json:"language"`
	Layout            string `json:"layout"`
	CloseBehavior     string `json:"closeBehavior"`
	ProxyMode         string `json:"proxyMode"`
	CustomModelMirror bool   `json:"customModelMirror"`
	LanEnabled        bool   `json:"lanEnabled"`
	CloudSync         bool   `json:"cloudSync"`
	ActiveEngine      string `json:"activeEngine"`
	ActiveModel       string `json:"activeModel"`
	AgentsDetected    int    `json:"agentsDetected"`
	AgentsEnabled     int    `json:"agentsEnabled"`
}

type telemetryBatch struct {
	SchemaVersion int                `json:"schemaVersion"`
	TelemetryID   string             `json:"telemetryId"`
	ClientVersion string             `json:"clientVersion"`
	OS            string             `json:"os"`
	Arch          string             `json:"arch"`
	Buckets       []*telemetryBucket `json:"buckets"`
}

func telemetryEndpoint() string {
	if endpoint := os.Getenv("RESPIRE_TELEMETRY_URL"); endpoint != "" {
		return endpoint
	}
	return "https://telemetry.rsrs.rs/v1/client2/batch"
}

func telemetryChoice(value, fallback string, choices ...string) string {
	for _, choice := range choices {
		if value == choice {
			return value
		}
	}
	return fallback
}

func (h *telemetryHub) configLocked(p host.Preferences) telemetryConfig {
	c := h.config
	c.Theme = telemetryChoice(p.Theme, "system", "system", "light", "dark")
	c.Language = telemetryChoice(p.Language, "", "en", "zh")
	c.Layout = telemetryChoice(p.Layout, "sidebar", "sidebar", "compact")
	c.CloseBehavior = telemetryChoice(p.CloseBehavior, "ask", "ask", "tray", "quit")
	c.ProxyMode = telemetryChoice(p.ProxyMode, "system", "system", "direct")
	c.CustomModelMirror = p.ModelMirror != "" && p.ModelMirror != "auto"
	if c.ActiveEngine != "" {
		c.ActiveEngine = telemetryChoice(c.ActiveEngine, "other", "cpu", "cuda", "metal", "vulkan", "rocm", "directml", "coreml")
	}
	if !telemetryModel.MatchString(c.ActiveModel) {
		c.ActiveModel = ""
	}
	c.AgentsDetected, c.AgentsEnabled = telemetryClamp(c.AgentsDetected, 32), telemetryClamp(c.AgentsEnabled, 32)
	return c
}

// Capture only allowlisted fields from snapshots already requested by the UI.
func (h *telemetryHub) observeState(state map[string]any) {
	h.mu.Lock()
	defer h.mu.Unlock()
	health, _ := state["health"].(map[string]any)
	engine, _ := state["engine"].(map[string]any)
	if instance, _ := health["instance_id"].(string); instance != "" {
		scope := fmt.Sprintf("%v/%s/%v", health["account_id"], instance, health["generation"])
		if scope != h.scope {
			h.scope = scope
			h.config.ActiveEngine, h.config.ActiveModel, h.config.CloudSync = "", "", false
		}
	}
	connected, hasConnection := state["connected"].(bool)
	model, hasModel := engine["model_profile"].(string)
	if state == nil || hasConnection && !connected {
		h.config.ActiveEngine, h.config.ActiveModel, h.config.CloudSync = "", "", false
	} else if hasModel || h.config.ActiveModel == "" {
		h.config.ActiveEngine, _ = engine["engine"].(string)
		h.config.ActiveModel = ""
		if telemetryModel.MatchString(model) {
			h.config.ActiveModel = model
		}
	}
	h.config.LanEnabled, _ = health["lan_enabled"].(bool)
}

func (h *telemetryHub) observeCatalog(data json.RawMessage, expectedScope ...string) {
	type selection struct {
		Model  string `json:"model"`
		Engine string `json:"engine"`
	}
	var catalog struct {
		Details struct {
			Active json.RawMessage `json:"active"`
		} `json:"details"`
		Summary struct {
			Active json.RawMessage `json:"active"`
		} `json:"summary"`
	}
	if json.Unmarshal(data, &catalog) != nil {
		return
	}
	active := catalog.Details.Active
	if len(active) == 0 {
		active = catalog.Summary.Active
	}
	if len(active) == 0 {
		return
	}
	var selected selection
	if json.Unmarshal(active, &selected) != nil {
		return
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(expectedScope) > 0 && expectedScope[0] != h.scope {
		return
	}
	h.config.ActiveEngine = ""
	if selected.Engine != "" {
		h.config.ActiveEngine = telemetryChoice(selected.Engine, "other", "cpu", "cuda", "metal", "vulkan", "rocm", "directml", "coreml")
	}
	h.config.ActiveModel = ""
	if telemetryModel.MatchString(selected.Model) {
		h.config.ActiveModel = selected.Model
	}
}

func (h *telemetryHub) observeAgents(targets []integrationTargetView) {
	detected, enabled := 0, 0
	for _, target := range targets {
		if target.Detected {
			detected++
		}
		if target.Enabled {
			enabled++
		}
	}
	h.mu.Lock()
	h.config.AgentsDetected, h.config.AgentsEnabled = detected, enabled
	h.mu.Unlock()
}

func (h *telemetryHub) observeStatus(data json.RawMessage, expectedScope ...string) {
	var status struct {
		Summary struct {
			Autosync bool `json:"autosync"`
		} `json:"summary"`
	}
	if json.Unmarshal(data, &status) != nil {
		return
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(expectedScope) > 0 && expectedScope[0] != h.scope {
		return
	}
	h.config.CloudSync = status.Summary.Autosync
}

func (h *telemetryHub) scopeToken() string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.scope
}

func (h *telemetryHub) batchLocked(d *desktop, buckets map[string]*telemetryBucket, config bool) telemetryBatch {
	buildVersion := d.m.ClientVersion
	if buildVersion == "" {
		buildVersion = version
	}
	if buildVersion == "" {
		buildVersion = "dev"
	}
	batch := telemetryBatch{SchemaVersion: 1, TelemetryID: h.store.TelemetryID, ClientVersion: buildVersion, OS: runtime.GOOS, Arch: runtime.GOARCH, Buckets: []*telemetryBucket{}}
	// Deep-copy because neither an HTTP request nor a preview may share live counters.
	data, _ := json.Marshal(buckets)
	copied := map[string]*telemetryBucket{}
	_ = json.Unmarshal(data, &copied)
	if config {
		c := h.configLocked(d.m.Preferences())
		telemetryGet(copied, telemetryDay(time.Now())).Config = &c
	}
	for _, bucket := range copied {
		batch.Buckets = append(batch.Buckets, bucket)
	}
	sort.Slice(batch.Buckets, func(i, j int) bool { return batch.Buckets[i].Day < batch.Buckets[j].Day })
	return batch
}

func (h *telemetryHub) preview(d *desktop) (any, error) {
	if d.m == nil || !d.m.Preferences().TelemetryEnabled {
		return map[string]any{"enabled": false, "endpoint": telemetryEndpoint(), "payload": nil}, nil
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if !d.m.Preferences().TelemetryEnabled {
		return map[string]any{"enabled": false, "endpoint": telemetryEndpoint(), "payload": nil}, nil
	}
	if err := h.initLocked(d); err != nil {
		return nil, err
	}
	h.pruneLocked(time.Now())
	if err := h.persistLocked(d); err != nil {
		return nil, err
	}
	return map[string]any{"enabled": true, "endpoint": telemetryEndpoint(), "payload": h.batchLocked(d, h.store.Daily, true)}, nil
}

func (h *telemetryHub) flush(d *desktop, parent context.Context, timeout time.Duration) error {
	ctx, cancel := context.WithTimeout(parent, timeout)
	defer cancel()
	for !h.flushMu.TryLock() {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(5 * time.Millisecond):
		}
	}
	defer h.flushMu.Unlock()
	if os.Getenv("RESPIRE_TELEMETRY_URL") == "" && os.Getenv("RSRS_INSTANCE_ID") != "" {
		return nil
	}
	if d.m == nil {
		return nil
	}
	h.mu.Lock()
	if !d.m.Preferences().TelemetryEnabled {
		h.mu.Unlock()
		return nil
	}
	if err := h.initLocked(d); err != nil {
		h.mu.Unlock()
		return err
	}
	h.pruneLocked(time.Now())
	today := telemetryDay(time.Now())
	sendConfig := h.store.ConfigSentDay != today
	batch := h.batchLocked(d, h.store.Pending, sendConfig)
	if len(batch.Buckets) == 0 {
		h.mu.Unlock()
		return nil
	}
	h.cancel = cancel
	generation := h.generation
	h.mu.Unlock()
	data, err := json.Marshal(batch)
	if err != nil {
		return err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, telemetryEndpoint(), bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	client := d.m.HTTPClient
	if client == nil {
		client = http.DefaultClient
	}
	// Keep the host transport/proxy policy, but do not forward telemetry on redirects.
	transport := *client
	transport.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	response, err := transport.Do(req)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	_, _ = io.Copy(io.Discard, io.LimitReader(response.Body, 4096))
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		return fmt.Errorf("telemetry HTTP %d", response.StatusCode)
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if generation != h.generation || !d.m.Preferences().TelemetryEnabled {
		return nil
	}
	h.cancel = nil
	for _, sent := range batch.Buckets {
		pending := h.store.Pending[sent.Day]
		if pending == nil {
			continue
		}
		for name, counts := range sent.Views {
			if v := pending.Views[name]; v != nil {
				v.Opens -= counts.Opens
				v.ValidVisits -= counts.ValidVisits
				v.DwellSec -= counts.DwellSec
				if v.Opens == 0 && v.ValidVisits == 0 && v.DwellSec == 0 {
					delete(pending.Views, name)
				}
			}
		}
		for name, count := range sent.Actions {
			pending.Actions[name] -= count
			if pending.Actions[name] <= 0 {
				delete(pending.Actions, name)
			}
		}
		if len(pending.Views) == 0 && len(pending.Actions) == 0 {
			delete(h.store.Pending, sent.Day)
		}
	}
	if sendConfig {
		h.store.ConfigSentDay = today
	}
	if err := h.persistLocked(d); err != nil {
		h.loadErr = err
		return err
	}
	return nil
}

func (d *desktop) telemetryBackground(ctx context.Context) {
	timer := time.NewTimer(time.Minute)
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-timer.C:
		}
		if err := d.telemetry.flush(d, ctx, 10*time.Second); err != nil {
			log.Printf("telemetry flush: %v", err)
		}
		timer.Reset(6 * time.Hour)
	}
}
