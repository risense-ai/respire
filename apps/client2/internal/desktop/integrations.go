package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"
)

type integrationPrefs struct {
	MCPEnabled       bool            `json:"mcpEnabled"`
	CLIDisabled      bool            `json:"cliDisabled,omitempty"`
	RecordActivity   bool            `json:"recordActivity"`
	InstalledPlugins map[string]bool `json:"installedPlugins,omitempty"`
	DisabledPlugins  map[string]bool `json:"disabledPlugins,omitempty"`
}

type integrationJob struct {
	ID        string    `json:"id"`
	Kind      string    `json:"kind"`
	TargetID  string    `json:"targetId,omitempty"`
	State     string    `json:"state"`
	Progress  int       `json:"progress"`
	Message   string    `json:"message,omitempty"`
	Error     string    `json:"error,omitempty"`
	UpdatedAt time.Time `json:"updatedAt"`
}

type integrationHub struct {
	mu      sync.Mutex
	prefsMu sync.Mutex
	pathMu  sync.Mutex
	seq     uint64
	jobs    map[string]integrationJob
	cancels map[string]context.CancelFunc
	done    map[string]chan struct{}
	paths   map[string]integrationPath
}

type integrationTargetView struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Capability string `json:"capability"` // "plugin" | "mcp"
	Detected   bool   `json:"detected"`
	Enabled    bool   `json:"enabled"`
	Auto       bool   `json:"auto"`
	Path       string `json:"path,omitempty"`
	Repo       string `json:"repo,omitempty"`
	Busy       bool   `json:"busy"`
	JobID      string `json:"jobId"`
	JobState   string `json:"jobState"`
	Progress   int    `json:"progress"`
	Detail     string `json:"detail"`
	JobMessage string `json:"jobMessage,omitempty"`
	JobError   string `json:"jobError,omitempty"`
}

func (d *desktop) integrationPrefsPath() string {
	return filepath.Join(d.m.Root, "integrations.json")
}

func (d *desktop) loadIntegrationPrefs() integrationPrefs {
	d.integrations.prefsMu.Lock()
	defer d.integrations.prefsMu.Unlock()
	prefs, _ := d.readIntegrationPrefs()
	return prefs
}

func (d *desktop) readIntegrationPrefs() (integrationPrefs, error) {
	prefs := integrationPrefs{MCPEnabled: true, RecordActivity: true}
	if d.m == nil || d.m.Root == "" {
		return prefs, nil
	}
	b, err := os.ReadFile(d.integrationPrefsPath())
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return prefs, nil
		}
		return prefs, err
	}
	err = json.Unmarshal(b, &prefs)
	return prefs, err
}

func (d *desktop) saveIntegrationPrefs(prefs integrationPrefs) error {
	d.integrations.prefsMu.Lock()
	defer d.integrations.prefsMu.Unlock()
	return d.writeIntegrationPrefs(prefs)
}

func (d *desktop) updateIntegrationPrefs(change func(*integrationPrefs)) error {
	d.integrations.prefsMu.Lock()
	defer d.integrations.prefsMu.Unlock()
	prefs, err := d.readIntegrationPrefs()
	if err != nil {
		return err
	}
	change(&prefs)
	return d.writeIntegrationPrefs(prefs)
}

func (d *desktop) writeIntegrationPrefs(prefs integrationPrefs) error {
	if d.m == nil || d.m.Root == "" {
		return errors.New("client data root unavailable")
	}
	if err := os.MkdirAll(d.m.Root, 0700); err != nil {
		return err
	}
	data, err := json.MarshalIndent(prefs, "", "  ")
	if err != nil {
		return err
	}
	return writeAtomicFile(d.integrationPrefsPath(), data, 0600)
}

func buildMCPConfigJSON(endpoint string) string {
	cfg := map[string]any{
		"mcpServers": map[string]any{
			"respire": map[string]any{
				"url": endpoint,
			},
		},
	}
	b, _ := json.MarshalIndent(cfg, "", "  ")
	return string(b)
}

func (d *desktop) buildIntegrationsState(ctx context.Context) map[string]any {
	prefs := d.loadIntegrationPrefs()
	boot := d.m.BootstrapStatus(ctx)
	cliJob, hasCLIJob := d.integrations.get("cli", "")
	mcpJob, hasMCPJob := d.integrations.get("mcp", "")

	e, homeErr := d.injectHome()
	endpoint := defaultRuntimeMCPURL
	if homeErr == nil {
		endpoint = e.runtimeMCPURL()
	}

	legacyTargets := []string{}
	targets := []integrationTargetView{}
	if homeErr == nil {
		plugins := map[string]*pluginStatus{}
		for _, item := range d.PluginStatuses(ctx) {
			p := item
			plugins[p.ID] = &p
		}
		seen := map[string]bool{}
		deepseekDetected := false
		for _, t := range injectTargets(e) {
			if t.State == "fresh" || t.State == "stale" {
				legacyTargets = append(legacyTargets, t.ID)
			}
			if t.ID == "deepseek" {
				deepseekDetected = t.LikelyInstalled
				continue
			}
			if t.ID == "generic" {
				continue
			}
			seen[t.ID] = true
			view := integrationTargetView{
				ID:       t.ID,
				Name:     t.Name,
				Detected: t.LikelyInstalled,
				Path:     t.Path,
			}
			if repo, ok := hostPluginRepo[t.ID]; ok {
				p := plugins[repo]
				view.Capability = "plugin"
				view.Repo = repo
				if p != nil {
					view.Enabled = !prefs.DisabledPlugins[view.ID] && (prefs.InstalledPlugins[view.ID] || p.Source)
					view.Auto = p.Auto
					if !p.Auto && view.Enabled {
						view.Detail = displayPath(e, p.Path)
					}
					view.Detected = view.Detected || p.Source || p.Command
				}
			} else {
				view.Capability = "mcp"
				view.Enabled = t.MCP != nil && t.MCP.State == "fresh"
				if t.MCP != nil {
					view.Detail = t.MCP.Path
				}
			}
			if job, ok := d.integrations.get("agent", t.ID); ok {
				view.Busy = job.State == "running"
				view.JobID, view.JobState, view.Progress = job.ID, job.State, job.Progress
				view.JobMessage = job.Message
				view.JobError = job.Error
			}
			targets = append(targets, view)
		}
		for _, ph := range pluginOnlyHosts {
			if seen[ph.id] {
				continue
			}
			p := plugins[ph.repo]
			view := integrationTargetView{
				ID:         ph.id,
				Name:       ph.name,
				Capability: "plugin",
				Repo:       ph.repo,
			}
			if p != nil {
				view.Enabled = !prefs.DisabledPlugins[view.ID] && (prefs.InstalledPlugins[view.ID] || p.Source)
				view.Auto = p.Auto
				if !p.Auto && view.Enabled {
					view.Detail = displayPath(e, p.Path)
				}
				view.Detected = p.Source || p.Command
			}
			if job, ok := d.integrations.get("agent", ph.id); ok {
				view.Busy = job.State == "running"
				view.JobID, view.JobState, view.Progress = job.ID, job.State, job.Progress
				view.JobMessage = job.Message
				view.JobError = job.Error
			}
			if ph.id == "dsh" {
				view.Detected = view.Detected || deepseekDetected
			}
			targets = append(targets, view)
		}
	}

	sort.SliceStable(targets, func(i, j int) bool {
		if targets[i].Detected != targets[j].Detected {
			return targets[i].Detected
		}
		if targets[i].Enabled != targets[j].Enabled {
			return targets[i].Enabled
		}
		return targets[i].Name < targets[j].Name
	})

	cliState := map[string]any{
		"enabled":             !prefs.CLIDisabled && boot.CLIVersion != "",
		"installed":           boot.CLIVersion != "",
		"version":             boot.CLIVersion,
		"path":                boot.CLIPath,
		"shellPathConfigured": boot.ShellPathConfigured,
		"busy":                hasCLIJob && cliJob.State == "running",
		"jobId":               cliJob.ID,
		"jobState":            cliJob.State,
		"progress":            cliJob.Progress,
		"message":             cliJob.Message,
		"error":               cliJob.Error,
	}
	mcpState := map[string]any{
		"enabled":    prefs.MCPEnabled,
		"endpoint":   endpoint,
		"configJson": buildMCPConfigJSON(endpoint),
		"busy":       hasMCPJob && mcpJob.State == "running",
		"jobId":      mcpJob.ID,
		"jobState":   mcpJob.State,
		"progress":   mcpJob.Progress,
		"message":    mcpJob.Message,
		"error":      mcpJob.Error,
	}
	d.telemetry.observeAgents(targets)
	return map[string]any{
		"cli":      cliState,
		"mcp":      mcpState,
		"activity": map[string]any{"enabled": prefs.RecordActivity},
		"legacyPrompts": map[string]any{
			"count":   len(legacyTargets),
			"targets": legacyTargets,
		},
		"targets": targets,
	}
}

func (d *desktop) integrationsRoute(w http.ResponseWriter, r *http.Request) bool {
	switch r.URL.Path {
	case "/api/integrations-state", "/api/integrations-toggle", "/api/integrations-cleanup-legacy", "/api/integrations-clear-grants":
	default:
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	writeError := func(status int, err error) {
		w.WriteHeader(status)
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": cleanDisplayText(err.Error())})
	}
	switch r.URL.Path {
	case "/api/integrations-state":
		if r.Method != http.MethodGet {
			writeError(http.StatusMethodNotAllowed, errors.New("method not allowed"))
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 5*time.Second)
		defer cancel()
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": scrubDesktopResult(d.buildIntegrationsState(ctx))})
		return true

	case "/api/integrations-toggle":
		var input struct {
			Kind   string `json:"kind"`
			ID     string `json:"id"`
			Enable bool   `json:"enable"`
			Mirror bool   `json:"mirror"`
		}
		if err := decodeClientJSON(w, r, 4096, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		switch input.Kind {
		case "activity":
			if err := d.updateIntegrationPrefs(func(p *integrationPrefs) { p.RecordActivity = input.Enable }); err != nil {
				writeError(http.StatusInternalServerError, err)
				return true
			}
			d.notifyUIStream()
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"queued": false, "enabled": input.Enable}})
			return true

		case "mcp", "cli":
			job := d.runIntegrationBackground(input.Kind, "", "Updating integration...", func(ctx context.Context) (string, error) {
				if input.Kind == "mcp" {
					return d.toggleMCPIntegration(ctx, input.Enable)
				}
				return d.toggleCLIIntegration(ctx, input.Enable)
			})
			w.WriteHeader(http.StatusAccepted)
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"queued": true, "jobId": job.ID}})
			return true

		case "agent":
			if strings.TrimSpace(input.ID) == "" {
				writeError(http.StatusBadRequest, errors.New("agent id is required"))
				return true
			}
			startMsg := "Configuring in background..."
			if !input.Enable {
				startMsg = "Disconnecting..."
			}
			job := d.runIntegrationBackground("agent", input.ID, startMsg, func(ctx context.Context) (string, error) {
				return d.toggleAgentIntegration(ctx, input.ID, input.Enable, input.Mirror)
			})
			w.WriteHeader(http.StatusAccepted)
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"queued": true, "jobId": job.ID}})
			return true

		default:
			writeError(http.StatusBadRequest, errors.New("invalid integration kind"))
			return true
		}

	case "/api/integrations-cleanup-legacy":
		var input struct{}
		if err := decodeClientJSON(w, r, 4096, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		e, err := d.injectHome()
		if err != nil {
			writeError(http.StatusInternalServerError, err)
			return true
		}
		cleaned := 0
		for _, t := range injectTargets(e) {
			if t.State == "fresh" || t.State == "stale" {
				if _, cleanErr := d.InjectSet(r.Context(), t.ID, false, false, "prompt"); cleanErr == nil {
					cleaned++
				}
			}
		}
		d.notifyUIStream()
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"cleaned": cleaned}})
		return true

	case "/api/integrations-clear-grants":
		var input struct{}
		if err := decodeClientJSON(w, r, 4096, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		cleared := 0
		for id := range mcpSpecs {
			if res, rmErr := d.InjectSet(r.Context(), id, false, false, "mcp"); rmErr == nil {
				if changed, ok := res["changed"].(bool); ok && changed {
					cleared++
				}
			}
		}
		d.notifyUIStream()
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"cleared": cleared}})
		return true
	}
	return false
}
