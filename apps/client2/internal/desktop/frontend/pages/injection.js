import { $, h, api, action, notify, panel } from "../ui/core.js";
import { heading } from "./overview.js";
import { hostIcons } from "../icons.js";
import { t } from "../ui/i18n.js";

const TOAST_MS = 3600;
const bar = (p) => {
  const pct = Math.max(8, Math.min(96, Number(p) || 15));
  return `<div class="ag-prog" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}"><i style="width:${pct}%"></i></div>`;
};
const hasBusy = (s) =>
  Boolean(s?.cli?.busy || s?.mcp?.busy || (s?.targets || []).some((it) => it.busy));

export function injection(root, ctx) {
  let state = null,
    showAll = false,
    loading = false,
    pollTimer = null;
  const activeJobs = new Map();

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
    panel(t("Developer Integrations"), `<div class="panel-body dev-int-list" data-dev-integrations></div>`) +
    panel(
      t("Agent Plugins & MCP"),
      `<div class="panel-body hint">${h(t("Detected tools are shown first. Toggles apply asynchronously in the background."))}</div><div class="panel-body" data-agents></div>`,
    );

  const trackAndNotify = (next) => {
    const entries = [
      ["cli", "rsrs CLI", next?.cli, next?.cli?.message || "CLI ready", next?.cli?.error],
      ["mcp", "MCP", next?.mcp, next?.mcp?.message || "Local MCP enabled", next?.mcp?.error],
      ...(next?.targets || []).map((it) => [
        `agent:${it.id}`,
        it.name,
        it,
        it.jobMessage || (it.enabled ? "Connected" : "Disconnected"),
        it.jobError,
      ]),
    ];
    for (const [key, name, obj, doneMsg, errMsg] of entries) {
      if (!obj) continue;
      if (obj.busy) {
        activeJobs.set(key, { id: obj.jobId || "pending", name });
      } else if (activeJobs.has(key)) {
        activeJobs.delete(key);
        if (errMsg) notify(`${name}: ${t(errMsg)}`, true);
        else notify(`${name} · ${t(doneMsg)}`, false, TOAST_MS);
      }
    }
  };

  const syncPoll = () => {
    clearTimeout(pollTimer);
    pollTimer = null;
    if (!root.isConnected || !hasBusy(state)) return;
    pollTimer = setTimeout(() => load(), 450);
  };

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
    const cliPct = Math.max(8, Math.min(96, Number(cli.progress) || 15));
    const mcpPct = Math.max(8, Math.min(96, Number(mcp.progress) || 15));
    const cliStatus = cli.busy
      ? `${t(cli.message || "Configuring in background...")} · ${cliPct}%`
      : cli.installed
        ? `${t("Ready")} · rsrs ${cli.version}`
        : cli.error || t("Not installed");
    const mcpStatus = mcp.busy
      ? `${t(mcp.message || "Configuring in background...")} · ${mcpPct}%`
      : mcp.enabled
        ? mcp.endpoint || ""
        : t("Disabled");
    $("[data-dev-integrations]", root).innerHTML =
      `<label class="dev-int-row"><input type="checkbox" class="ip-check" data-dev-toggle="cli"${cli.enabled || cli.busy ? " checked" : ""}${cli.busy ? " disabled" : ""} /><span class="dev-int-copy"><strong>${h(t("Integrate with Respire CLI (rsrs)"))}</strong><small data-cli-status>${h(cliStatus)}</small>${cli.busy ? bar(cli.progress) : ""}</span></label>` +
      `<div class="dev-int-group"><label class="dev-int-row"><input type="checkbox" class="ip-check" data-dev-toggle="mcp"${mcp.enabled ? " checked" : ""}${mcp.busy ? " disabled" : ""} /><span class="dev-int-copy"><strong>${h(t("Integrate with MCP clients"))}</strong><small>${h(mcpStatus)}</small>${mcp.busy ? bar(mcp.progress) : ""}</span></label>` +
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
      const pct = Math.max(8, Math.min(96, Number(it.progress) || 15));
      const manualReady = !it.busy && !it.jobError && it.enabled && it.capability === "plugin" && it.auto === false;
      const status = it.busy
        ? `${t(it.jobMessage || "Configuring in background...")} · ${pct}%`
        : it.jobError
          ? t(it.jobError)
          : manualReady
            ? t("Package ready · Load folder in host")
            : it.enabled
              ? `${t("Connected")}${it.detail ? " · " + it.detail : ""}`
              : it.detected
                ? t("Detected")
                : t("Not detected");
      const dot = it.busy ? "stale" : it.jobError ? "err" : it.enabled ? "on" : "";
      const extra = manualReady
        ? `<button type="button" class="ag-mini-btn" data-copy-path="${h(it.detail || it.path || "")}">${h(t("Copy Path"))}</button>`
        : "";
      return `<div class="ag-row${it.busy ? " drifted" : ""}" data-row="${h(it.id)}"><span class="ag-icon" aria-hidden="true">${icon(it)}</span><div class="ag-who"><div class="ag-name"><strong>${h(it.name)}</strong><span class="ag-tag">${h(cap)}</span></div><div class="ag-line"><span class="ag-dot ${dot}"></span><small${!it.busy && it.jobError ? ' class="danger-text"' : ""}>${h(status)}</small></div>${it.busy ? bar(it.progress) : ""}</div>${extra}<label class="ag-switch"><input type="checkbox" data-agent-toggle="${h(it.id)}"${it.enabled || it.busy ? " checked" : ""}${it.busy ? " disabled" : ""} /><span class="ag-slider"></span></label></div>`;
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

  const applyState = (next) => {
    if (!root.isConnected || !next) return;
    trackAndNotify(next);
    state = next;
    render();
    syncPoll();
  };

  async function load() {
    if (loading || !root.isConnected) return;
    loading = true;
    try {
      applyState(await api("integrations-state"));
    } catch (err) {
      if (root.isConnected)
        $("[data-agents]", root).innerHTML = `<div class="empty">${h(err.message)}</div>`;
    } finally {
      loading = false;
      syncPoll();
    }
  }

  root.addEventListener("change", (ev) => {
    const dev = ev.target.closest("[data-dev-toggle]");
    if (dev) {
      const kind = dev.dataset.devToggle;
      const enable = dev.checked;
      if (state && state[kind]) {
        state[kind].enabled = enable;
        if (kind !== "activity") {
          state[kind].busy = true;
          state[kind].progress = 15;
          state[kind].message = "Configuring in background...";
          state[kind].error = "";
          activeJobs.set(kind, { id: "pending", name: kind === "cli" ? "rsrs CLI" : "MCP" });
        }
      }
      renderDev();
      syncPoll();
      api("integrations-toggle", { kind, enable })
        .catch((err) => {
          activeJobs.delete(kind);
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
        row.progress = 15;
        row.jobMessage = enable ? "Configuring in background..." : "Removing Agent integration...";
        row.jobError = "";
        activeJobs.set(`agent:${id}`, { id: "pending", name: row.name });
      }
      renderAgents();
      syncPoll();
      api("integrations-toggle", { kind: "agent", id, enable })
        .catch((err) => {
          activeJobs.delete(`agent:${id}`);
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
    } else if (btn.hasAttribute("data-copy-path")) {
      action(btn, async () => {
        await navigator.clipboard.writeText(btn.dataset.copyPath || "");
        notify(t("Plugin folder path copied."), false, TOAST_MS);
      });
    } else if (btn.hasAttribute("data-copy-mcp")) {
      action(btn, async () => {
        await navigator.clipboard.writeText(state?.mcp?.configJson || "{}");
        notify(t("MCP configuration copied."), false, TOAST_MS);
      });
    } else if (btn.hasAttribute("data-clear-mcp")) {
      action(btn, async () => {
        const res = await api("integrations-clear-grants", {});
        notify(`${t("Cleared MCP configurations:")} ${res?.cleared ?? 0}`, false, TOAST_MS);
        await load();
      });
    } else if (btn.hasAttribute("data-view-activity")) {
      ctx.navigate("operations");
    } else if (btn.hasAttribute("data-cleanup-legacy")) {
      action(btn, async () => {
        const res = await api("integrations-cleanup-legacy", {});
        notify(`${t("Cleaned legacy prompt blocks:")} ${res?.cleaned ?? 0}`, false, TOAST_MS);
        await load();
      });
    }
  });

  const onStream = (ev) => applyState(ev.detail);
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
