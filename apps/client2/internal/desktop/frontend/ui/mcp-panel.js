import { h, api, action, confirm, notify, panel, pairs } from "./core.js";
import { t } from "./i18n.js";

const TOKEN_SOURCE_LABELS = {
  hash: "Configured (stored hash)",
  env: "Configured (environment variable)",
  invalid: "Invalid configuration",
  none: "Not configured",
};

export function lanRows(lan = {}, tr = t) {
  const enabled = Boolean(lan.lanEnabled);
  const configured = Boolean(lan.lanConfigured);
  let statusText = enabled
    ? tr("Enabled (0.0.0.0)")
    : tr("Disabled (127.0.0.1 only)");
  if (configured !== enabled) {
    statusText = configured
      ? tr("Configured (pending restart)")
      : tr("Disabled (pending restart)");
  }
  const sourceKey = lan.lanTokenSource || "none";
  const tokenText = tr(TOKEN_SOURCE_LABELS[sourceKey] || TOKEN_SOURCE_LABELS.none);
  return [
    [tr("LAN listener"), statusText],
    [tr("Access token"), tokenText],
  ];
}

export function mcpPanel(root, ctx) {
  let lan = {}, mcpState = {}, visibleOnceToken = "", disposed = false;
  let tokenResetPending = false;
  const controller = new AbortController();
  const section = document.createElement("section");
  section.className = "section-gap";
  section.dataset.mcpPanel = "1";
  section.dataset.lanPanel = "1";
  section.innerHTML = panel(t("MCP & LAN Access"),
    `<div data-mcp-status></div>` +
    `<div class="setting-row"><div><strong>${h(t("Allow LAN devices & Agents"))}</strong><p>${h(t("Localhost connects without a token; when enabled, other LAN machines or Agents can connect using an access token."))}</p></div><input type="checkbox" data-lan-toggle aria-label="${h(t("Allow LAN devices & Agents"))}"></div>` +
    `<div class="panel-body lan-actions">` +
    `<button type="button" class="primary" data-copy-local-mcp>${h(t("Copy Local MCP Config"))}</button>` +
    `<button type="button" data-copy-lan-mcp>${h(t("Copy LAN MCP Config"))}</button>` +
    `<button type="button" data-lan-token-reset>${h(t("Generate / Reset LAN Token"))}</button>` +
    `<button type="button" data-lan-token-revoke>${h(t("Revoke LAN Token"))}</button></div>` +
    `<div class="panel-body" data-lan-token-once hidden></div>`);
  root.append(section);
  const toggle = section.querySelector("[data-lan-toggle]");
  const revokeBtn = section.querySelector("[data-lan-token-revoke]");
  const onceBox = section.querySelector("[data-lan-token-once]");
  const alive = () => !disposed && root.isConnected;
  const localUrl = () => mcpState?.localUrl || `${(ctx.desktop?.endpoint || "http://127.0.0.1:15169").replace(/\/$/, "")}/mcp`;
  const lanUrl = () => mcpState?.lanUrl || `http://<LAN_IP>:${new URL(localUrl()).port || "80"}/mcp`;

  function clearOnceToken() {
    visibleOnceToken = "";
    onceBox.replaceChildren();
    onceBox.hidden = true;
  }
  async function copyConfig(local) {
    const config = { type: "http", url: local ? localUrl() : lanUrl() };
    if (!local) config.headers = { Authorization: `Bearer ${visibleOnceToken || "<YOUR_LAN_TOKEN>"}` };
    await navigator.clipboard.writeText(JSON.stringify({ mcpServers: { respire: config } }, null, 2));
    notify(t(local ? "MCP configuration copied." : "LAN MCP configuration copied."));
  }
  function showOnceToken(token) {
    visibleOnceToken = token;
    onceBox.hidden = false;
    onceBox.innerHTML = `<p class="warning-text">${h(t("Shown once only. Copy now and store securely."))}</p>` +
      `<pre data-lan-token-value class="lan-token-value">${h(token)}</pre><div class="lan-actions">` +
      `<button type="button" class="primary" data-lan-token-copy>${h(t("Copy token"))}</button>` +
      `<button type="button" data-lan-token-copy-mcp>${h(t("Copy LAN MCP Config"))}</button>` +
      `<button type="button" data-lan-token-dismiss>${h(t("Dismiss"))}</button></div>`;
  }
  function syncRevokeButton() {
    const source = lan.lanTokenSource || "none";
    revokeBtn.disabled = source === "none" || source === "env";
    revokeBtn.title = source === "env" ? t("Managed by environment variable; cannot revoke from settings.") : "";
  }
  function update(nextLan = ctx.desktop?.lan || {}, mcp = mcpState) {
    if (!alive()) return;
    lan = nextLan || {};
    if (visibleOnceToken && !tokenResetPending && lan.lanTokenSource !== "hash") clearOnceToken();
    mcpState = mcp || {};
    toggle.checked = Boolean(lan.lanConfigured ?? lan.lanEnabled);
    const lanActive = Boolean(lan.lanEnabled || lan.lanConfigured);
    section.querySelector("[data-mcp-status]").innerHTML = pairs([
      [t("Local MCP (No Auth)"), localUrl()],
      [t("LAN MCP (Bearer Auth)"), lanActive ? lanUrl() : t("Disabled (127.0.0.1 only)")],
      ...lanRows(lan, t),
    ]);
    syncRevokeButton();
  }
  async function refresh(mcp) {
    if (!alive()) return;
    try {
      const next = mcp ?? (await api("integrations-state", undefined, controller.signal))?.mcp;
      if (alive()) update(ctx.desktop?.lan, next);
    } catch (error) {
      if (alive()) notify(error.message, true);
    }
  }
  toggle.onchange = () => {
    const nextEnabled = toggle.checked;
    action(toggle, async () => {
      try {
        const result = await api("lan-set", { enabled: nextEnabled });
        if (!alive()) return;
        await ctx.refresh();
        if (!alive()) return;
        update();
        notify(t(result?.runtimeRunning && result.restarted === false
          ? "LAN setting saved; restart local runtime to apply."
          : nextEnabled ? "LAN sharing enabled." : "LAN sharing disabled."));
      } catch (error) { toggle.checked = !nextEnabled; throw error; }
    });
  };
  async function onClick(event) {
    const btn = event.target.closest("button");
    if (!btn) return;
    try {
      await action(btn, async () => {
        if (btn.hasAttribute("data-copy-local-mcp")) return copyConfig(true);
        if (btn.matches("[data-copy-lan-mcp], [data-lan-token-copy-mcp]")) return copyConfig(false);
        if (btn.hasAttribute("data-lan-token-dismiss")) return clearOnceToken();
        if (btn.hasAttribute("data-lan-token-copy")) {
          try {
            await navigator.clipboard.writeText(visibleOnceToken);
            notify(t("LAN token copied."));
          } catch { notify(t("Clipboard unavailable. Copy the token manually before dismissing."), true); }
          return;
        }
        const source = lan.lanTokenSource || "none";
        if (btn.hasAttribute("data-lan-token-reset")) {
          if (source === "hash" && !(await confirm(t("Generate / Reset LAN Token"),
            t("Generating a new LAN token replaces any previously stored token and immediately invalidates older tokens."), t("Generate")))) return;
          if (!alive()) return;
          const result = await api("lan-token-reset", {});
          if (!alive()) return;
          tokenResetPending = true;
          try {
            if (result?.token) showOnceToken(result.token);
            await ctx.refresh();
          } finally { tokenResetPending = false; }
        } else if (btn.hasAttribute("data-lan-token-revoke")) {
          if (source === "env") return notify(t("Managed by environment variable; cannot revoke from settings."), true);
          if (!(await confirm(t("Revoke LAN Token"),
            t("Revoking removes the stored LAN token hash and immediately blocks LAN clients using it."), t("Revoke")))) return;
          if (!alive()) return;
          await api("lan-token-revoke", {});
          if (!alive()) return;
          clearOnceToken();
          await ctx.refresh();
          if (alive()) notify(t("LAN token revoked."));
        }
        update();
      });
    } finally { if (alive()) syncRevokeButton(); }
  }
  section.addEventListener("click", onClick);
  update();
  refresh();
  return {
    update, refresh, clearOnceToken,
    dispose() {
      disposed = true;
      controller.abort();
      clearOnceToken();
      toggle.onchange = null;
      section.removeEventListener("click", onClick);
    },
  };
}
