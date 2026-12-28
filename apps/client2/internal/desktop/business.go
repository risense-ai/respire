package desktop

import "respire-client2/internal/i18n"

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"math"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"respire-client2/internal/host"
)

func (d *desktop) businessRoute(w http.ResponseWriter, r *http.Request) bool {
	if d.runtimeOperationRoute(w, r) {
		return true
	}
	var result any
	var err error
	switch {
	case r.Method == "GET" && r.URL.Path == "/api/task-events":
		d.taskStreams.serve(w, r, d.m, d.closing)
		return true
	case r.Method == "GET" && r.URL.Path == "/api/task":
		task, _, found := d.m.WatchTask(r.URL.Query().Get("id"))
		if !found {
			w.WriteHeader(http.StatusGone)
		}
		result = task
	case r.URL.Path == "/api/library-create" || r.URL.Path == "/api/library-migrate":
		var target host.LibraryDestination
		if err = decodeClientJSON(w, r, 8192, &target); err != nil || r.URL.RawQuery != "" {
			if errors.Is(err, errClientForbidden) {
				w.WriteHeader(http.StatusForbidden)
			} else {
				w.WriteHeader(http.StatusBadRequest)
			}
			err = errors.New("invalid library destination")
			break
		}
		if r.URL.Path == "/api/library-migrate" {
			err = d.m.MigrateLocalLibrary(r.Context(), target)
			if err != nil {
				var problem *host.RuntimeHTTPError
				if errors.As(err, &problem) && problem.Status == http.StatusConflict {
					w.WriteHeader(http.StatusConflict)
				}
				// Keep native factor errors and session paths inside the host.
				err = errors.New("library migration unconfirmed")
			}
		} else {
			ctx, cancel := context.WithTimeout(r.Context(), 40*time.Second)
			defer cancel()
			err = d.m.CreateLocalLibrary(ctx, target)
		}
		if err == nil {
			result = map[string]string{"local": "ready"}
		}
	case r.Method == "GET" && r.URL.Path == "/api/runtime-status":
		ctx, cancel := context.WithTimeout(r.Context(), 6*time.Second)
		defer cancel()
		scope := d.telemetry.scopeToken()
		result, err = d.m.RuntimeStatus(ctx)
		if err == nil {
			d.telemetry.observeStatus(result.(json.RawMessage), scope)
		}
	case r.Method == "GET" && r.URL.Path == "/api/live-telemetry":
		ctx, cancel := context.WithTimeout(r.Context(), 1500*time.Millisecond)
		defer cancel()
		_, body, healthErr := d.m.Health(ctx)
		if healthErr != nil {
			err = healthErr
			break
		}
		result = body
	case r.Method == "GET" && r.URL.Path == "/api/operations":
		result = d.m.Operations()
	case r.Method == "GET" && r.URL.Path == "/api/runtime-release":
		ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
		defer cancel()
		_, metadata, releaseErr := d.m.LatestRuntime(ctx)
		err = releaseErr
		result = map[string]any{"version": metadata.RuntimeVersion, "channel": d.m.Preferences().RuntimeChannel}
	case r.Method == "GET" && r.URL.Path == "/api/model-variants":
		ctx, cancel := context.WithTimeout(r.Context(), 4*time.Second)
		defer cancel()
		result, err = d.m.ModelVariants(ctx, r.URL.Query().Get("model"))
	case r.Method == "GET" && r.URL.Path == "/api/model-profile-state":
		ctx, cancel := context.WithTimeout(r.Context(), 6*time.Second)
		defer cancel()
		scope := d.telemetry.scopeToken()
		catalog, catalogErr := d.m.ModelCatalogRPC(ctx)
		if catalogErr == nil {
			d.telemetry.observeCatalog(catalog, scope)
		}
		progress, progressErr := d.m.ModelProgress(ctx)
		result = map[string]any{"catalog": catalog, "progress": progress}
		err = catalogErr
		if err == nil {
			err = progressErr
		}
	case r.URL.Path == "/api/model-configure":
		if r.Method != "POST" || r.Header.Get("X-Respire-Client") != "1" {
			w.WriteHeader(http.StatusForbidden)
			err = errors.New(i18n.Message0a8050e64dca06f2)
			break
		}
		var body struct {
			Model   string `json:"model"`
			Variant string `json:"variant"`
		}
		if err = json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&body); err != nil {
			break
		}
		ctx, cancel := context.WithTimeout(r.Context(), 20*time.Second)
		defer cancel()
		err = d.m.ModelConfigure(ctx, body.Model, body.Variant)
		result = i18n.Messaged502ce7316e94834
	case r.URL.Path == "/api/model-switch":
		if r.Method != "POST" || r.Header.Get("X-Respire-Client") != "1" {
			w.WriteHeader(http.StatusForbidden)
			err = errors.New(i18n.Message0a8050e64dca06f2)
			break
		}
		var body struct {
			Model   string `json:"model"`
			Engine  string `json:"engine"`
			Variant string `json:"variant"`
		}
		if err = json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&body); err != nil {
			break
		}
		if body.Engine == "" {
			body.Engine = "cpu"
		}
		ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
		defer cancel()
		receipt, switchErr := d.m.StartModelSwitch(ctx, body.Model, body.Engine, body.Variant)
		result, err = receipt, switchErr
		if err != nil {
			d.telemetry.action(d, "model.switch_fail."+classifyTelemetryErr(err))
		} else {
			d.telemetry.watchSwitch(d, receipt)
		}
	case r.URL.Path == "/api/model-download":
		if r.Method != "POST" || r.Header.Get("X-Respire-Client") != "1" {
			w.WriteHeader(http.StatusForbidden)
			err = errors.New(i18n.Message0a8050e64dca06f2)
			break
		}
		var body struct {
			Model   string `json:"model"`
			Variant string `json:"variant"`
			Mirror  string `json:"mirror"`
		}
		if err = json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&body); err != nil {
			break
		}
		id, startErr := d.m.StartModelDownload(body.Model, body.Variant, body.Mirror)
		if startErr != nil {
			w.WriteHeader(modelActionStatus(startErr))
			err = startErr
			break
		}
		result = map[string]string{"id": id}
		d.telemetry.action(d, "model.download_start")
	case r.URL.Path == "/api/model-download-cancel":
		if r.Method != "POST" || r.Header.Get("X-Respire-Client") != "1" {
			w.WriteHeader(http.StatusForbidden)
			err = errors.New(i18n.Message0a8050e64dca06f2)
			break
		}
		var body struct {
			ID    string `json:"id"`
			Pause bool   `json:"pause"`
		}
		if err = json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&body); err != nil {
			break
		}
		if !d.m.CancelDownload(body.ID, body.Pause) {
			w.WriteHeader(http.StatusConflict)
			err = errors.New("Download is no longer active")
			break
		}
		result = i18n.Messageb4504619611a78dc
		d.telemetry.action(d, "model.download_cancel")
	case r.Method == "GET" && r.URL.Path == "/api/operation":
		result, err = d.m.Operation(r.URL.Query().Get("id"))
	case isBusinessActionRoute(r.URL.Path):
		if r.Method != "POST" || r.Header.Get("X-Respire-Client") != "1" || r.Header.Get("Content-Type") != "application/json" {
			w.WriteHeader(http.StatusForbidden)
			err = errors.New(i18n.Message0a8050e64dca06f2)
			break
		}
		var input struct {
			Name        string          `json:"name"`
			ID          string          `json:"id"`
			TransportID string          `json:"transportId"`
			Args        json.RawMessage `json:"args"`
			Confirmed   bool            `json:"confirmed"`
			Secret      string          `json:"secret"`
			Kind        string          `json:"kind"`
			Language    string          `json:"language"`
			Target      string          `json:"target"`
			Mirror      bool            `json:"mirror"`
			Path        string          `json:"path"`
			Height      float64         `json:"height"`
			Enable      bool            `json:"enable"`
			Mode        string          `json:"mode"`
			Scope       string          `json:"scope"`
		}
		decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20))
		decoder.DisallowUnknownFields()
		if err = decoder.Decode(&input); err != nil {
			break
		}
		var trailing any
		if decoder.Decode(&trailing) != io.EOF {
			err = errors.New(i18n.Messaged8d27c196a37710e)
			break
		}
		switch r.URL.Path {
		case "/api/execute":
			result, err = d.m.Submit(input.Name, input.ID, input.Args, input.Confirmed, input.Secret)
		case "/api/operation-recover":
			result, err = d.m.Recover(input.ID)
		case "/api/operation-continue":
			if !input.Confirmed {
				err = errors.New(i18n.Message8a9d7f7e44d45996)
			} else {
				result, err = d.m.Continue(input.ID, input.TransportID, input.Args)
			}
		case "/api/operation-ack":
			err = d.m.Acknowledge(input.ID)
			result = i18n.Messagef25d87b7046229b8
		case "/api/recovery-material-ack":
			if !input.Confirmed {
				err = errors.New(i18n.Messageaa26c60c18de075a)
			} else {
				err = d.m.AcknowledgeRecoveryMaterial(input.ID)
				result = i18n.Messagebc6212c007be96f5
			}
		case "/api/file-dialog":
			result, err = d.chooseFile(input.Kind)
		case "/api/open-dashboard":
			err = d.app.Browser.OpenURL("https://dash.rsrs.rs")
			result = i18n.Messagefba6b9761cb1a021
		case "/api/open-main":
			if d.panel != nil {
				d.panel.Hide()
			}
			d.window.Show()
			d.window.Focus()
			result = i18n.Messagebbc5abe8f949585a
		case "/api/window-hide":
			if d.window != nil {
				d.window.Hide()
			}
			result = "hidden"
		case "/api/window-quit":
			go d.quitApp()
			result = "quitting"
		case "/api/panel-size":
			height := int(math.Round(input.Height))
			if height < 320 {
				height = 320
			}
			if height > 1600 {
				height = 1600
			}
			if d.panel != nil {
				d.panel.SetSize(360, height)
			}
			result = height
		case "/api/open-releases":
			d.mu.Lock()
			clientVer := d.clientVersion
			d.mu.Unlock()
			url, ok := resolveReleaseOpenURL(clientVer, input.Target)
			if !ok {
				err = errors.New(i18n.Message6cb2dab1c83226a7)
				break
			}
			err = d.app.Browser.OpenURL(url)
			result = i18n.Messagea5939c53799f0cf9
		case "/api/cli-language":
			err = d.m.SetCLILanguage(input.Language)
			result = i18n.Messagea04d157f09029173
		case "/api/open-data-dir":
			ctx, cancel := context.WithTimeout(r.Context(), 6*time.Second)
			defer cancel()
			var status json.RawMessage
			status, err = d.m.RuntimeStatus(ctx)
			var state struct {
				Summary struct {
					DataDir string `json:"data_dir"`
				} `json:"summary"`
			}
			if err == nil {
				err = json.Unmarshal(status, &state)
			}
			if err != nil {
				break
			}
			if state.Summary.DataDir == "" {
				err = errors.New("Runtime data directory is unavailable")
				break
			}
			command := "xdg-open"
			if runtime.GOOS == "windows" {
				command = "explorer"
			} else if runtime.GOOS == "darwin" {
				command = "open"
			}
			cmd := exec.Command(command, host.WindowsDOSPath(state.Summary.DataDir))
			if err = cmd.Start(); err == nil {
				go func() { _ = cmd.Wait() }()
			}
			result = "opened"
		case "/api/open-model-dir":
			// Reveal a model file in the OS file manager; only paths inside the
			// configured models directories are accepted.
			abs, ok, absErr := allowModelRevealPath(d.m.DataRoot, d.m.ModelDir(), input.Path)
			if absErr != nil {
				err = absErr
				break
			}
			if !ok {
				err = errors.New(i18n.Messagea32ad328c9836b84)
				break
			}
			var cmd *exec.Cmd
			switch runtime.GOOS {
			case "windows":
				cmd = exec.Command("explorer", "/select,"+abs)
			case "darwin":
				cmd = exec.Command("open", "-R", abs)
			default:
				cmd = exec.Command("xdg-open", filepath.Dir(abs))
			}
			if err = cmd.Start(); err == nil {
				result = i18n.Message2ee5cba974e9f728
			}
		case "/api/diagnostics-export":
			ctx, cancel := context.WithTimeout(r.Context(), 5*time.Second)
			health, _, healthErr := d.m.Health(ctx)
			cancel()
			auto, _ := d.isAutostartEnabled()
			info, _ := d.m.Installed()
			d.mu.Lock()
			update := map[string]any{
				"state": d.app.Updater.State(), "latest": d.clientVersion, "source": d.clientSource,
				"notes": d.clientNotes, "error": d.clientError,
			}
			d.mu.Unlock()
			report := map[string]any{
				"generatedAt": time.Now().UTC(), "clientVersion": version, "platform": host.Platform(),
				"endpoint": d.m.Endpoint, "root": d.m.Root, "preferences": d.m.Preferences(),
				"proxy":     d.m.ProxyInfo(),
				"autostart": auto, "task": d.m.TaskSnapshot(), "connected": healthErr == nil,
				"installed": info, "health": health, "healthError": errorText(healthErr),
				"clientUpdate": update, "operations": d.m.Operations(),
			}
			err = writeJSONFile(input.Path, scrubDesktopResult(report))
			result = i18n.Message6da4b8699c0c6609
		}
	default:
		return false
	}
	if err != nil {
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": cleanDisplayText(err.Error())})
	} else {
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": scrubDesktopResult(result)})
	}
	return true
}

func isBusinessActionRoute(path string) bool {
	switch path {
	case "/api/execute", "/api/operation-recover", "/api/operation-continue",
		"/api/operation-ack", "/api/recovery-material-ack", "/api/file-dialog",
		"/api/open-dashboard", "/api/open-main", "/api/window-hide",
		"/api/window-quit", "/api/panel-size", "/api/open-releases",
		"/api/cli-language", "/api/open-model-dir", "/api/open-data-dir",
		"/api/diagnostics-export":
		return true
	default:
		return false
	}
}

func resolveReleaseOpenURL(clientVer, target string) (string, bool) {
	const monorepoReleases = "https://github.com/risense-ai/respire/releases"
	clientURL := monorepoReleases
	if clientVer != "" {
		clientURL = monorepoReleases + "/tag/client2-v" + clientVer
	}
	if targetURL, ok := map[string]string{
		"client":        clientURL,
		"client-mirror": "https://gh-proxy.com/" + clientURL,
		"cli":           monorepoReleases,
		"cli-mirror":    "https://gh-proxy.com/" + monorepoReleases,
	}[target]; ok {
		return targetURL, true
	}
	if repo, ok := strings.CutPrefix(target, "plugin-"); ok {
		mirrorPrefix := ""
		if stripped, mirrored := strings.CutPrefix(repo, "mirror-"); mirrored {
			repo = stripped
			mirrorPrefix = "https://gh-proxy.com/"
		}
		for _, spec := range integrationCatalog {
			if spec.repo == repo && repo != "" {
				return mirrorPrefix + "https://github.com/risense-ai/" + repo, true
			}
		}
	}
	return "", false
}

// preferencePatchKeys is the canonical allowlist of patchable preference
// keys. patchPreferences applies them and api.go's actionInput shape check
// carries a matching JSON field for each, so the two lists cannot drift.
var preferencePatchKeys = []string{
	"telemetryEnabled",
	"autoRuntime", "autoUpdate", "runtimeChannel", "clientChannel",
	"layout", "theme", "language", "modelMirror", "proxyMode", "clientUpdateInterval", "runtimeUpdateInterval",
	"clientAutoUpdate", "clientAutoRestart", "runtimeAutoUpdate", "runtimeAutoRestart",
	"sidebarWidth", "memoryIndexWidth",
	"onboardingVersion", "onboardingCompleted", "onboardingStep", "onboardingSyncChoice", "closeBehavior",
}

// preferencePatchTargets maps each allowlisted key onto its Preferences
// field for patchPreferences.
func preferencePatchTargets(p *host.Preferences) map[string]any {
	return map[string]any{
		"telemetryEnabled":      &p.TelemetryEnabled,
		"autoRuntime":           &p.AutoRuntime,
		"autoUpdate":            &p.AutoUpdate,
		"runtimeChannel":        &p.RuntimeChannel,
		"clientChannel":         &p.ClientChannel,
		"layout":                &p.Layout,
		"theme":                 &p.Theme,
		"language":              &p.Language,
		"modelMirror":           &p.ModelMirror,
		"proxyMode":             &p.ProxyMode,
		"clientUpdateInterval":  &p.ClientUpdateInterval,
		"runtimeUpdateInterval": &p.RuntimeUpdateInterval,
		"clientAutoUpdate":      &p.ClientAutoUpdate,
		"clientAutoRestart":     &p.ClientAutoRestart,
		"runtimeAutoUpdate":     &p.RuntimeAutoUpdate,
		"runtimeAutoRestart":    &p.RuntimeAutoRestart,
		"sidebarWidth":          &p.SidebarWidth,
		"memoryIndexWidth":      &p.MemoryIndexWidth,
		"onboardingVersion":     &p.OnboardingVersion,
		"onboardingCompleted":   &p.OnboardingCompleted,
		"onboardingStep":        &p.OnboardingStep,
		"onboardingSyncChoice":  &p.OnboardingSyncChoice,
		"closeBehavior":         &p.CloseBehavior,
	}
}

// patchPreferences overlays only the fields present in the request body onto
// the stored preferences, so partial form posts never reset fields they do
// not render.
func patchPreferences(base host.Preferences, body []byte) (host.Preferences, error) {
	var keys map[string]json.RawMessage
	if err := json.Unmarshal(body, &keys); err != nil {
		return base, err
	}
	p := base
	targets := preferencePatchTargets(&p)
	for _, key := range preferencePatchKeys {
		raw, ok := keys[key]
		if !ok {
			continue
		}
		if err := json.Unmarshal(raw, targets[key]); err != nil {
			return base, err
		}
	}
	_, clientPresent := keys["clientChannel"]
	_, runtimePresent := keys["runtimeChannel"]
	if clientPresent && !runtimePresent {
		p.RuntimeChannel = p.ClientChannel
	}
	if runtimePresent && !clientPresent {
		p.ClientChannel = p.RuntimeChannel
	}
	mirror, err := host.NormalizeModelMirror(p.ModelMirror)
	if err != nil {
		return base, err
	}
	p.ModelMirror = mirror
	return p, nil
}

func writeJSONFile(path string, value any) error {
	data, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(path, append(data, '\n'), 0600)
}

func pathWithinDir(root, abs string) bool {
	if root == "" {
		return false
	}
	rel, err := filepath.Rel(root, abs)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}

func allowModelRevealPath(dataRoot, modelDir, target string) (string, bool, error) {
	if strings.TrimSpace(target) == "" {
		return "", false, nil
	}
	abs, err := filepath.Abs(host.WindowsDOSPath(target))
	if err != nil {
		return "", false, err
	}
	abs = host.WindowsDOSPath(abs)
	dataRoot = host.WindowsDOSPath(dataRoot)
	modelDir = host.WindowsDOSPath(modelDir)
	modelsRoot := ""
	if dataRoot != "" {
		modelsRoot = filepath.Join(dataRoot, "models")
	}
	return abs, pathWithinDir(modelDir, abs) || pathWithinDir(modelsRoot, abs), nil
}

func errorText(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}
