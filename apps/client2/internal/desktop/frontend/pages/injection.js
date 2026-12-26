import { panel } from "../ui/core.js";
import { heading } from "./overview.js";
import { t } from "../ui/i18n.js";
import { agentIntegrations } from "../ui/agent-integrations.js";
import { mcpPanel } from "../ui/mcp-panel.js";

export function injection(root, ctx) {
  root.innerHTML = heading(t("Developer & Agent Integrations"),
    t("Copy a prompt into your Agent to install Respire. Local detection refreshes when this window regains focus.")) +
    `<div data-mcp-container></div>` +
    panel(t("Agent Plugins & MCP"), `<div class="panel-body" data-agents></div>`);
  const mcp = mcpPanel(root.querySelector("[data-mcp-container]"), ctx);
  const agents = agentIntegrations(root.querySelector("[data-agents]"));
  return {
    update() { mcp.update(ctx.desktop?.lan); agents.update?.(); },
    refresh() { return Promise.all([mcp.refresh(), agents.refresh()]); },
    dispose() { mcp.dispose(); agents.dispose(); },
  };
}
