import { $, h } from "../ui/core.js";
import { t } from "../ui/i18n.js";
import { agentIntegrations } from "../ui/agent-integrations.js";

export function agentSteps(wizard, { frame, complete }) {
  let view;
  function disposeAgents() { view?.dispose(); view = null; }
  function renderAgents(body) {
    const state = wizard.state;
    if (!state || state.done) return;
    disposeAgents();
    body.innerHTML = frame(
      t("Developer & Agent Integrations"),
      t("Copy a prompt into your Agent to install Respire. Local detection refreshes when this window regains focus."),
      `<div class="stack" data-agent-list></div>`,
      `<button type="button" data-finish>${h(t("Continue"))}</button>`,
    );
    view = agentIntegrations($("[data-agent-list]", body));
    $("[data-finish]", body).addEventListener("click", () => {
      if (wizard.state === state && !state.done) complete();
    });
  }

  return { renderAgents, disposeAgents };
}
