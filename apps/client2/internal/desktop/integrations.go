package desktop

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"net/url"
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
	port := "15169"
	if d.m != nil {
		if endpoint, err := url.Parse(d.m.Endpoint); err == nil && endpoint.Port() != "" {
			port = endpoint.Port()
		}
	}
	localURL := "http://127.0.0.1:" + port + "/mcp"
	lanURL := "http://" + detectPrimaryLANIPv4() + ":" + port + "/mcp"
	mcp := map[string]string{"localUrl": localURL, "lanUrl": lanURL}
	paths, err := localIntegrationPaths()
	if err != nil {
		return map[string]any{"targets": []integrationTargetView{}, "genericPrompt": genericMCPPrompt, "mcp": mcp, "error": err.Error()}
	}
	state := detectIntegrations(paths)
	state["mcp"] = mcp
	d.telemetry.observeAgents(state["targets"].([]integrationTargetView))
	return state
}

func detectPrimaryLANIPv4() string {
	interfaces, err := net.Interfaces()
	if err != nil {
		return "<LAN_IP>"
	}
	fallback := "<LAN_IP>"
	for _, iface := range interfaces {
		if iface.Flags&net.FlagUp == 0 || iface.Flags&net.FlagLoopback != 0 {
			continue
		}
		addresses, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, address := range addresses {
			ip, _, err := net.ParseCIDR(address.String())
			if err != nil || ip.To4() == nil || ip.IsLoopback() || ip.IsLinkLocalUnicast() || !ip.IsGlobalUnicast() {
				continue
			}
			if ip.IsPrivate() {
				return ip.String()
			}
			if fallback == "<LAN_IP>" {
				fallback = ip.String()
			}
		}
	}
	return fallback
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
