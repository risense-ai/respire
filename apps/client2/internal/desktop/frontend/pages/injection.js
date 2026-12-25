import { $, all, h, api, action, notify, panel } from "../ui/core.js";
import { heading } from "./overview.js";
import { hostIcons } from "../icons.js";
import { t } from "../ui/i18n.js";

export function injection(root, ctx) {
  let state = null,
    showAll = false,
    loading = false,
    pollTimer = null;

  const icon = (item) => {
    const ic = hostIcons[item.id];
    if (!ic) return h((String(item.name || "?").trim()[0] || "?").toUpperCase());
    return ic.img ? `<img src="${h(ic.img)}" alt="">` : ic.svg;
  };

  root.innerHTML =
    heading(
      t("Developer & Agent Integrations"),
      t("Connect Respire CLI, local MCP clients, and native Agent plugins without modifying your prompt files."),
    ) +
    `<div data-legacy-banner hidden></div>` +
    panel(
      t("Developer Integrations"),
      `<div class="panel-body dev-int-list" data-dev-integrations></div>`,
    ) +
    panel(
      t("Agent Plugins & MCP"),
      `<div class="panel-body hint">${h(t("Detected tools are shown first. Toggles apply asynchronously in the background."))}</div><div class="panel-body" data-agents></div>`,
    );

  const renderLegacy = () => {
    const banner = $("[data-legacy-banner]", root);
    const count = state?.legacyPrompts?.count || 0;
    banner.hidden = count === 0;
    banner.innerHTML = count
      ? `<div class="panel legacy-banner"><div class="panel-body row"><span>${h(t("Detected legacy prompt blocks:"))} <strong>${h(count)}</strong></span><button type="button" data-cleanup-legacy>${h(t("Clean up legacy prompt blocks"))}</button></div></div>`
      : "";
  };

  const renderDev = () => {
    const cli = state?.cli || {};
    const mcp = state?.mcp || {};
    const act = state?.activity || { enabled: true };
    const cliStatus = cli.busy
      ? t("Configuring in background...")
      : cli.installed
        ? `${t("Ready")} · rsrs ${cli.version}`
        : cli.error || t("Not installed");
    const mcpStatus = mcp.busy
      ? t("Configuring in background...")
      : mcp.enabled
        ? mcp.endpoint || ""
        : t("Disabled");
    $("[data-dev-integrations]", root).innerHTML =
      `<label class="dev-int-row"><input type="checkbox" class="ip-check" data-dev-toggle="cli"${cli.enabled || cli.busy ? " checked" : ""} /><span class="dev-int-copy"><strong>${h(t("Integrate with Respire CLI (rsrs)"))}</strong><small data-cli-status>${h(cliStatus)}</small></span></label>` +
      `<div class="dev-int-group"><label class="dev-int-row"><input type="checkbox" class="ip-check" data-dev-toggle="mcp"${mcp.enabled ? " checked" : ""} /><span class="dev-int-copy"><strong>${h(t("Integrate with MCP clients"))}</strong><small>${h(mcpStatus)}</small></span></label>` +
      `<div class="dev-int-actions"><button type="button" data-copy-mcp>${h(t("Copy MCP Config"))}</button><button type="button" data-clear-mcp>${h(t("Clear MCP Grants"))}</button></div></div>` +
      `<div class="dev-int-group"><label class="dev-int-row"><input type="checkbox" class="ip-check" data-dev-toggle="activity"${act.enabled ? " checked" : ""} /><span class="dev-int-copy"><strong>${h(t("Record and display Agent activity"))}</strong><small>${h(t("Log recall and write calls from CLI, MCP, and plugins."))}</small></span></label>` +
      `<div class="dev-int-actions"><button type="button" data-view-activity>${h(t("View Activity"))}</button></div></div>`;
  };

  const renderAgents = () => {
    const list = $("[data-agents]", root);
    const items = state?.targets || [];
    if (!items.length) {
      list.innerHTML = `<div class="empty">${h(t("No Agent targets available."))}</div>`;
      return;
    }
    const detected = items.filter((it) => it.detected);
    const rest = items.filter((it) => !it.detected);
    const shown = showAll ? items : detected;
    const rows = shown.map((it) => {
      const cap = it.capability === "plugin" ? t("Plugin") : "MCP";
      const status = it.busy
        ? it.jobMessage || t("Configuring in background...")
        : it.jobError
          ? it.jobError
          : it.enabled
            ? t("Connected")
            : it.detected
              ? t("Detected")
              : t("Not detected");
      const dot = it.busy ? "stale" : it.enabled ? "on" : "";
      return `<div class="ag-row${it.busy ? " drifted" : ""}" data-row="${h(it.id)}"><span class="ag-icon" aria-hidden="true">${icon(it)}</span><div class="ag-who"><div class="ag-name"><strong>${h(it.name)}</strong><span class="ag-tag">${h(cap)}</span></div><div class="ag-line"><span class="ag-dot ${dot}"></span><small>${h(status)}</small></div></div><label class="ag-switch"><input type="checkbox" data-agent-toggle="${h(it.id)}"${it.enabled || it.busy ? " checked" : ""} /><span class="ag-slider"></span></label></div>`;
    });
    list.innerHTML =
      (rows.length ? rows.join("") : `<div class="empty">${h(t("No detected Agents yet."))}</div>`) +
      (rest.length
        ? `<div class="ag-fold"><button type="button" data-fold>${h(showAll ? t("Hide undetected tools") : t("Show undetected tools"))} (${h(rest.length)})</button></div>`
        : "");
  };

  const render = () => {
    if (!root.isConnected) return;
    renderLegacy();
    renderDev();
    renderAgents();
  };

  const schedulePoll = () => {
    clearTimeout(pollTimer);
    if (!root.isConnected || !state) return;
    const busy =
      state.cli?.busy ||
      state.mcp?.busy ||
      (state.targets || []).some((it) => it.busy);
    if (busy) pollTimer = setTimeout(load, 1500);
  };

  async function load() {
    if (loading || !root.isConnected) return;
    loading = true;
    try {
      const next = await api("integrations-state");
      if (!root.isConnected) return;
      state = next;
      render();
      schedulePoll();
    } catch (err) {
      if (root.isConnected)
        $("[data-agents]", root).innerHTML = `<div class="empty">${h(err.message)}</div>`;
    } finally {
      loading = false;
    }
  }

  root.addEventListener("change", (ev) => {
    const dev = ev.target.closest("[data-dev-toggle]");
    if (dev) {
      const kind = dev.dataset.devToggle;
      const enable = dev.checked;
      if (state && state[kind]) {
        state[kind].enabled = enable;
        if (kind !== "activity") state[kind].busy = true;
      }
      renderDev();
      api("integrations-toggle", { kind, enable })
        .then(() => {
          if (kind !== "activity") notify(t("Applying in background..."));
          schedulePoll();
        })
        .catch((err) => {
          notify(err.message, true);
          load();
        });
      return;
    }
    const ag = ev.target.closest("[data-agent-toggle]");
    if (ag) {
      const id = ag.dataset.agentToggle;
      const enable = ag.checked;
      const row = (state?.targets || []).find((it) => it.id === id);
      if (row) {
        row.enabled = enable;
        row.busy = true;
        row.jobMessage = t("Configuring in background...");
        row.jobError = "";
      }
      renderAgents();
      api("integrations-toggle", { kind: "agent", id, enable })
        .then(() => {
          notify(t("Applying in background..."));
          schedulePoll();
        })
        .catch((err) => {
          notify(err.message, true);
          load();
        });
    }
  });

  root.addEventListener("click", (ev) => {
    const btn = ev.target.closest("button");
    if (!btn) return;
    if (btn.hasAttribute("data-fold")) {
      showAll = !showAll;
      renderAgents();
    } else if (btn.hasAttribute("data-copy-mcp")) {
      action(btn, async () => {
        await navigator.clipboard.writeText(state?.mcp?.configJson || "{}");
        notify(t("MCP configuration copied."));
      });
    } else if (btn.hasAttribute("data-clear-mcp")) {
      action(btn, async () => {
        const res = await api("integrations-clear-grants", {});
        notify(`${t("Cleared MCP configurations:")} ${res?.cleared ?? 0}`);
        await load();
      });
    } else if (btn.hasAttribute("data-view-activity")) {
      ctx.navigate("operations");
    } else if (btn.hasAttribute("data-cleanup-legacy")) {
      action(btn, async () => {
        const res = await api("integrations-cleanup-legacy", {});
        notify(`${t("Cleaned legacy prompt blocks:")} ${res?.cleaned ?? 0}`);
        await load();
      });
    }
  });

  const onStream = (ev) => {
    if (!root.isConnected || !ev.detail) return;
    state = ev.detail;
    render();
  };
  document.addEventListener("respire-integrations", onStream);
  load();
  return {
    refresh: load,
    update: () => {},
    dispose() {
      clearTimeout(pollTimer);
      document.removeEventListener("respire-integrations", onStream);
    },
  };
}
