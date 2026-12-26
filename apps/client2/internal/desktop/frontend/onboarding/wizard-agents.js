import { messages as i18nMessages } from "../ui/i18n/messages.js";
import { $, all, h, api } from "../ui/core.js";
import { t } from "../ui/i18n.js";

export function agentSteps(wizard, { connected, frame, root, render, complete }) {
  function defaultSelection() {
    const sel = new Set();
    for (const it of wizard.state.agentTargets || []) if (it.detected) sel.add(it.id);
    return sel;
  }

  async function renderAgents(body) {
    const nextBtn = `<button type="button" data-finish>${h(t("Continue"))}</button>`;
    const wireNext = () => $("[data-finish]", body).addEventListener("click", () => complete());
    if (!connected()) {
      body.innerHTML = frame(i18nMessages.m5053d66690eedc1a, i18nMessages.m5994bb4654df4b4f, i18nMessages.m5b2c03c868d9d1f7, nextBtn);
      wireNext();
      return;
    }
    if (!wizard.state.agentTargets) {
      const state = wizard.state;
      body.innerHTML = frame(i18nMessages.m5053d66690eedc1a, i18nMessages.m5994bb4654df4b4f, i18nMessages.m8cefe3932e4191fe, nextBtn);
      wireNext();
      try {
        const res = await api("integrations-state");
        if (wizard.state !== state || state.done) return;
        wizard.state.agentTargets = (res.targets || []).map((it) => ({ ...it, detected: Boolean(it.detected) }));
      } catch {
        if (wizard.state !== state || state.done) return;
        try {
          const legacy = await api("inject-targets");
          if (wizard.state !== state || state.done) return;
          wizard.state.agentTargets = (legacy.targets || []).map((it) => ({ id: it.id, name: it.name, capability: it.plugin ? "plugin" : "mcp", detected: Boolean(it.likelyInstalled), enabled: it.state === "fresh" }));
        } catch {
          if (wizard.state !== state || state.done) return;
          wizard.state.agentTargets = [];
        }
      }
      if (root.isConnected && !state.done && wizard.state === state && wizard.state?.step === "agents") render();
      return;
    }
    const eligible = (wizard.state.agentTargets || []).filter((it) => it.detected);
    if (!wizard.state.agentSelected) wizard.state.agentSelected = defaultSelection();
    body.innerHTML = frame(
      t("Developer & Agent Integrations"),
      t("Selected tools are configured asynchronously in the background after you continue."),
      `<div class="stack" data-agent-list>${
        eligible.length
          ? eligible.map((it) => `<label class="wizard-agent-row"><input type="checkbox" class="ip-check" data-agent-target="${h(it.id)}"${wizard.state.agentSelected.has(it.id) ? " checked" : ""}><span class="wizard-agent-copy"><strong>${h(it.name)}</strong><small>${h(it.capability === "plugin" ? t("Plugin") : "MCP")}</small></span></label>`).join("")
          : `<div class="empty">${h(t("No detected Agents yet."))}</div>`
      }</div>`,
      (eligible.length ? `<button type="button" class="primary" data-agent-apply>${h(t("Apply in background & continue"))}</button>` : "") + nextBtn,
    );
    all("[data-agent-target]", body).forEach((input) =>
      input.addEventListener("change", () => {
        if (input.checked) wizard.state.agentSelected.add(input.dataset.agentTarget);
        else wizard.state.agentSelected.delete(input.dataset.agentTarget);
      }),
    );
    $("[data-agent-apply]", body)?.addEventListener("click", () => {
      for (const id of wizard.state.agentSelected) {
        api("integrations-toggle", { kind: "agent", id, enable: true }).catch(() => {});
      }
      complete();
    });
    wireNext();
  }

  return { renderAgents };
}
