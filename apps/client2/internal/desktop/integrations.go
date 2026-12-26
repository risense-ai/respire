package desktop

import (
	"context"
	"encoding/json"
	"net/http"
)

type integrationTargetView struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Capability string `json:"capability"`
	Detected   bool   `json:"detected"`
	Installed  bool   `json:"installed"`
	Prompt     string `json:"prompt"`
	Detail     string `json:"detail,omitempty"`
	Error      string `json:"error,omitempty"`
}

const genericMCPPrompt = "Configure Respire as an MCP server in this client's user configuration using command `rsrs` with arguments [\"mcp\"]. Preserve other settings and verify the connection."

func (d *desktop) buildIntegrationsState(_ context.Context) map[string]any {
	paths, err := localIntegrationPaths()
	if err != nil {
		return map[string]any{"targets": []integrationTargetView{}, "genericPrompt": genericMCPPrompt, "error": err.Error()}
	}
	state := detectIntegrations(paths)
	d.telemetry.observeAgents(state["targets"].([]integrationTargetView))
	return state
}

func (d *desktop) integrationsRoute(w http.ResponseWriter, r *http.Request) bool {
	if r.URL.Path != "/api/integrations-state" {
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	if r.Method != http.MethodGet {
		w.Header().Set("Allow", http.MethodGet)
		w.WriteHeader(http.StatusMethodNotAllowed)
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": "method not allowed"})
		return true
	}
	json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": scrubDesktopResult(d.buildIntegrationsState(r.Context()))})
	return true
}
