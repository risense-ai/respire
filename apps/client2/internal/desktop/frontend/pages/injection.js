import { panel } from "../ui/core.js";
import { heading } from "./overview.js";
import { t } from "../ui/i18n.js";
import { agentIntegrations } from "../ui/agent-integrations.js";

export function injection(root) {
  root.innerHTML = heading(t("Developer & Agent Integrations"),
    t("Copy a prompt into your Agent to install Respire. Local detection refreshes when this window regains focus.")) +
    panel(t("Agent Plugins & MCP"), `<div class="panel-body" data-agents></div>`);
  const view = agentIntegrations(root.querySelector("[data-agents]"));
  return { ...view, update() {} };
}
