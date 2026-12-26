import { h, api, action, notify } from "./core.js";
import { t } from "./i18n.js";
import { hostIcons } from "../icons.js";

export function agentIntegrations(root) {
  let state = null, loading = false, refreshQueued = false, disposed = false;
  const controller = new AbortController();
  const alive = () => !disposed && root.isConnected;
  const icon = item => {
    const value = hostIcons[item.id];
    return value?.img ? `<img src="${h(value.img)}" alt="">` : value?.svg || h(item.name?.[0] || "?");
  };
  const render = () => {
    if (!alive()) return;
    const items = (state?.targets || []).filter(item => item.detected);
    root.innerHTML = (state?.error ? `<p role="alert">${h(state.error)}</p>` : "") +
      (items.length ? items.map(item =>
        `<div class="ag-row" data-row="${h(item.id)}"><span class="ag-icon" aria-hidden="true">${icon(item)}</span>` +
        `<div class="ag-who"><div class="ag-name"><strong>${h(item.name)}</strong><span class="ag-tag">${h(item.capability === "plugin" ? t("Plugin") : "MCP")}</span></div>` +
        (item.error ? `<small role="alert">${h(item.error)}</small>` : "") + `</div>` +
        (item.installed ? `<span class="ag-tag" data-installed>${h(t("Installed"))}</span>` :
          `<button type="button" data-copy-install="${h(item.id)}"${item.prompt ? "" : " disabled"}>${h(t("Copy Install Prompt"))}</button>`) + `</div>`
      ).join("") : `<div class="empty">${h(t("No detected Agents yet."))}</div>`) +
      `<div class="ag-fold"><button type="button" data-copy-generic${state?.genericPrompt ? "" : " disabled"}>${h(t("Copy Generic MCP Prompt"))}</button></div>`;
  };
  async function refresh() {
    if (!alive()) return;
    if (loading) { refreshQueued = true; return; }
    loading = true;
    try {
      const next = await api("integrations-state", undefined, controller.signal);
      if (alive()) { state = next; render(); }
    } catch (error) {
      if (alive()) { state = { error: error.message }; render(); }
    } finally {
      loading = false;
      if (refreshQueued && alive()) { refreshQueued = false; refresh(); }
    }
  }
  function onClick(event) {
    const button = event.target.closest("[data-copy-install], [data-copy-generic]");
    if (!button) return;
    const prompt = button.hasAttribute("data-copy-generic") ? state?.genericPrompt :
      state?.targets?.find(item => item.id === button.dataset.copyInstall && item.detected && !item.installed)?.prompt;
    if (!prompt) return;
    action(button, async () => {
      await navigator.clipboard.writeText(prompt);
      notify(t("Install prompt copied."), false, 3600);
    });
  }
  function onFocus() { if (!alive()) dispose(); else refresh(); }
  function dispose() {
    disposed = true;
    controller.abort();
    root.removeEventListener("click", onClick);
    window.removeEventListener("focus", onFocus);
  }
  root.addEventListener("click", onClick);
  window.addEventListener("focus", onFocus);
  render();
  refresh();
  return { refresh, dispose };
}
