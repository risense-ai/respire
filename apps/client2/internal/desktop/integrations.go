package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"respire-client2/internal/host"
)

type integrationPrefs struct {
	MCPEnabled     bool `json:"mcpEnabled"`
	RecordActivity bool `json:"recordActivity"`
}

type integrationJob struct {
	ID        string    `json:"id"`
	Kind      string    `json:"kind"`
	TargetID  string    `json:"targetId,omitempty"`
	State     string    `json:"state"`
	Message   string    `json:"message,omitempty"`
	Error     string    `json:"error,omitempty"`
	UpdatedAt time.Time `json:"updatedAt"`
}

type integrationHub struct {
	mu   sync.Mutex
	seq  uint64
	jobs map[string]integrationJob
}

func (h *integrationHub) key(kind, targetID string) string {
	if targetID != "" {
		return kind + ":" + targetID
	}
	return kind
}

func (h *integrationHub) start(kind, targetID, message string) integrationJob {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.jobs == nil {
		h.jobs = map[string]integrationJob{}
	}
	h.seq++
	job := integrationJob{
		ID:        fmt.Sprintf("int-%d-%d", time.Now().Unix(), h.seq),
		Kind:      kind,
		TargetID:  targetID,
		State:     "running",
		Message:   message,
		UpdatedAt: time.Now().UTC(),
	}
	h.jobs[h.key(kind, targetID)] = job
	return job
}

func (h *integrationHub) finish(kind, targetID, message string, err error) integrationJob {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.jobs == nil {
		h.jobs = map[string]integrationJob{}
	}
	prev := h.jobs[h.key(kind, targetID)]
	prev.Kind = kind
	prev.TargetID = targetID
	prev.UpdatedAt = time.Now().UTC()
	if err != nil {
		prev.State = "failed"
		prev.Error = err.Error()
		prev.Message = ""
	} else {
		prev.State = "done"
		prev.Message = message
		prev.Error = ""
	}
	h.jobs[h.key(kind, targetID)] = prev
	return prev
}

func (h *integrationHub) get(kind, targetID string) (integrationJob, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	job, ok := h.jobs[h.key(kind, targetID)]
	return job, ok
}

type integrationTargetView struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Capability string `json:"capability"` // "plugin" | "mcp"
	Detected   bool   `json:"detected"`
	Enabled    bool   `json:"enabled"`
	Auto       bool   `json:"auto,omitempty"`
	Path       string `json:"path,omitempty"`
	Repo       string `json:"repo,omitempty"`
	Busy       bool   `json:"busy"`
	JobMessage string `json:"jobMessage,omitempty"`
	JobError   string `json:"jobError,omitempty"`
}

func (d *desktop) integrationPrefsPath() string {
	return filepath.Join(d.m.Root, "integrations.json")
}

func (d *desktop) loadIntegrationPrefs() integrationPrefs {
	prefs := integrationPrefs{MCPEnabled: true, RecordActivity: true}
	if d.m == nil || d.m.Root == "" {
		return prefs
	}
	b, err := os.ReadFile(d.integrationPrefsPath())
	if err != nil {
		return prefs
	}
	_ = json.Unmarshal(b, &prefs)
	return prefs
}

func (d *desktop) saveIntegrationPrefs(prefs integrationPrefs) error {
	if d.m == nil || d.m.Root == "" {
		return errors.New("client data root unavailable")
	}
	if err := os.MkdirAll(d.m.Root, 0700); err != nil {
		return err
	}
	return writeJSONFile(d.integrationPrefsPath(), prefs)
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
		for _, t := range injectTargets(e) {
			if t.State == "fresh" || t.State == "stale" {
				legacyTargets = append(legacyTargets, t.ID)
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
					view.Enabled = p.Source
					view.Auto = p.Auto
					view.Detected = view.Detected || p.Source || p.Command
				}
			} else {
				view.Capability = "mcp"
				view.Enabled = t.MCP != nil && t.MCP.State == "fresh"
			}
			if job, ok := d.integrations.get("agent", t.ID); ok {
				view.Busy = job.State == "running"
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
				view.Enabled = p.Source
				view.Auto = p.Auto
				view.Detected = p.Source || p.Command
			}
			if job, ok := d.integrations.get("agent", ph.id); ok {
				view.Busy = job.State == "running"
				view.JobMessage = job.Message
				view.JobError = job.Error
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
		"enabled":             boot.CLIVersion != "",
		"installed":           boot.CLIVersion != "",
		"version":             boot.CLIVersion,
		"path":                boot.CLIPath,
		"shellPathConfigured": boot.ShellPathConfigured,
		"busy":                hasCLIJob && cliJob.State == "running",
		"message":             cliJob.Message,
		"error":               cliJob.Error,
	}
	mcpState := map[string]any{
		"enabled":    prefs.MCPEnabled,
		"endpoint":   endpoint,
		"configJson": buildMCPConfigJSON(endpoint),
		"busy":       hasMCPJob && mcpJob.State == "running",
		"message":    mcpJob.Message,
		"error":      mcpJob.Error,
	}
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

func decodeIntegrationJSON(w http.ResponseWriter, r *http.Request, dst any) error {
	media, _, mediaErr := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" || mediaErr != nil || media != "application/json" {
		return errIntegrationForbidden
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 4096))
	if err != nil {
		return err
	}
	dec := json.NewDecoder(strings.NewReader(string(body)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return err
	}
	var extra any
	if trailing := dec.Decode(&extra); trailing != io.EOF {
		return errors.New("integration request must contain one JSON object")
	}
	return nil
}

var errIntegrationForbidden = errors.New("desktop integration action requires a JSON POST from the client")

func (d *desktop) runIntegrationBackground(kind, targetID, startMsg string, fn func(context.Context) (string, error)) integrationJob {
	job := d.integrations.start(kind, targetID, startMsg)
	d.notifyUIStream()
	go func() {
		bgCtx, cancel := context.WithTimeout(context.Background(), 10*time.Minute)
		defer cancel()
		msg, err := fn(bgCtx)
		d.integrations.finish(kind, targetID, msg, err)
		d.notifyUIStream()
	}()
	return job
}

func (d *desktop) toggleAgentIntegration(ctx context.Context, id string, enable, mirror bool) (string, error) {
	isPlugin := false
	if _, ok := hostPluginRepo[id]; ok {
		isPlugin = true
	} else {
		for _, ph := range pluginOnlyHosts {
			if ph.id == id {
				isPlugin = true
				break
			}
		}
	}
	if isPlugin {
		if enable {
			res, err := d.InjectSet(ctx, id, true, mirror, "plugin")
			if err != nil {
				return "", err
			}
			if msg, ok := res["message"].(string); ok && msg != "" {
				return msg, nil
			}
			return "Plugin installed and connected", nil
		}
		if hasMCPSpec(id) {
			if _, err := d.InjectSet(ctx, id, false, false, "mcp"); err != nil {
				return "", err
			}
		}
		return "MCP disconnected (plugin remains managed by host UI)", nil
	}
	if !hasMCPSpec(id) {
		return "", fmt.Errorf("unknown integration target: %s", id)
	}
	if _, err := d.InjectSet(ctx, id, enable, false, "mcp"); err != nil {
		return "", err
	}
	if enable {
		return "MCP configured", nil
	}
	return "MCP removed", nil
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
		if err := decodeIntegrationJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
				status = http.StatusForbidden
			}
			writeError(status, err)
			return true
		}
		switch input.Kind {
		case "activity":
			prefs := d.loadIntegrationPrefs()
			prefs.RecordActivity = input.Enable
			if err := d.saveIntegrationPrefs(prefs); err != nil {
				writeError(http.StatusInternalServerError, err)
				return true
			}
			d.notifyUIStream()
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"queued": false, "enabled": input.Enable}})
			return true

		case "mcp":
			prefs := d.loadIntegrationPrefs()
			prefs.MCPEnabled = input.Enable
			if err := d.saveIntegrationPrefs(prefs); err != nil {
				writeError(http.StatusInternalServerError, err)
				return true
			}
			job := d.runIntegrationBackground("mcp", "", "Updating MCP integration...", func(ctx context.Context) (string, error) {
				if input.Enable {
					return "Local MCP enabled", nil
				}
				for id := range mcpSpecs {
					_, _ = d.InjectSet(ctx, id, false, false, "mcp")
				}
				return "Local MCP disconnected", nil
			})
			w.WriteHeader(http.StatusAccepted)
			json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"queued": true, "jobId": job.ID}})
			return true

		case "cli":
			job := d.runIntegrationBackground("cli", "", "Configuring CLI in background...", func(ctx context.Context) (string, error) {
				if !input.Enable {
					return "CLI remains installed in ~/.rsrs/bin", nil
				}
				promo, err := d.m.EnsureEmbeddedBootstrap(ctx)
				if err != nil {
					return "", err
				}
				if !promo.Found {
					if err := d.m.InstallCLI(ctx); err != nil {
						return "", err
					}
				}
				if err := host.ConfigureUserShellPath(); err != nil {
					return "CLI ready (manual PATH setup needed)", nil
				}
				return "CLI ready", nil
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
		if err := decodeIntegrationJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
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
		if err := decodeIntegrationJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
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
