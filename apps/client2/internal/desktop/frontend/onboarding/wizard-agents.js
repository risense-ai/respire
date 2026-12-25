import { messages as i18nMessages } from "../ui/i18n/messages.js";
import { $, all, h, api } from "../ui/core.js";
import { t } from "../ui/i18n.js";
import { wizardImportStep } from "../pages/session-import.js";

export function agentSteps(wizard, { goto, connected, frame, root, render, backButton, ctx, pause, complete }) {
  function defaultSelection() {
    const sel = new Set();
    for (const it of wizard.state.agentTargets || []) if (it.detected) sel.add(it.id);
    return sel;
  }

  async function renderAgents(body) {
    const nextBtn = `<button type="button" data-finish>${h(t("Continue"))}</button>`;
    const wireNext = () => $("[data-finish]", body).addEventListener("click", () => goto("import"));
    if (!connected()) {
      body.innerHTML = frame(i18nMessages.m5053d66690eedc1a, i18nMessages.m5994bb4654df4b4f, i18nMessages.m5b2c03c868d9d1f7, nextBtn);
      wireNext();
      return;
    }
    if (!wizard.state.agentTargets) {
      body.innerHTML = frame(i18nMessages.m5053d66690eedc1a, i18nMessages.m5994bb4654df4b4f, i18nMessages.m8cefe3932e4191fe, nextBtn);
      wireNext();
      try {
        const res = await api("integrations-state");
        wizard.state.agentTargets = (res.targets || []).map((it) => ({ ...it, detected: Boolean(it.detected) }));
      } catch {
        try {
          const legacy = await api("inject-targets");
          wizard.state.agentTargets = (legacy.targets || []).map((it) => ({ id: it.id, name: it.name, capability: it.plugin ? "plugin" : "mcp", detected: Boolean(it.likelyInstalled), enabled: it.state === "fresh" }));
        } catch {
          wizard.state.agentTargets = [];
        }
      }
      if (root.isConnected && wizard.state.step === "agents") render();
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
      goto("import");
    });
    wireNext();
  }

  function renderImport(body) {
    body.innerHTML = frame(
      i18nMessages.mbc3a954af6871f0e,
      i18nMessages.m5b5d3b7bfc6eed6c,
      '<div data-import-mount></div>',
      backButton("agents") + `${i18nMessages.mbf8804a669b87b74}`,
    );
    wizardImportStep($("[data-import-mount]", body), {
      ...ctx,
      get desktop() { return ctx.desktop; },
      navigate: (page) => { pause(); ctx.navigate(page); },
    });
    $("[data-finish-import]", body).addEventListener("click", () => complete());
  }
  return { renderAgents, renderImport };
}
