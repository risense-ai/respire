import {
  $,
  h,
  api,
  action,
  confirm,
  notify,
  panel,
  pairs,
} from "../ui/core.js";
import { applyTranslations, t } from "../ui/i18n.js";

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
    [tr("LAN status"), statusText],
    [tr("LAN token"), tokenText],
  ];
}

export function lanPanel(root, ctx) {
  let currentLan = {};
  const section = document.createElement("section");
  section.className = "section-gap";
  section.dataset.lanPanel = "1";
  section.innerHTML = panel(
    "LAN Sharing",
    `<div class="setting-row"><div><strong>${h("Allow LAN access (0.0.0.0)")}</strong><p>${h("Listen on all network interfaces for LAN clients. Disabled by default (loopback only).")}</p></div><input type="checkbox" data-lan-toggle aria-label="${h("Allow LAN access (0.0.0.0)")}"></div>` +
      `<div class="panel-body" data-lan-status></div>` +
      `<div class="panel-body" style="display:flex;flex-wrap:wrap;gap:8px">` +
      `<button type="button" class="primary" data-lan-token-reset>${h("Generate / Reset LAN Token")}</button>` +
      `<button type="button" data-lan-token-revoke>${h("Revoke LAN Token")}</button>` +
      `</div>` +
      `<div class="panel-body" data-lan-token-once hidden></div>`,
  );
  root.append(section);

  const toggle = $("[data-lan-toggle]", section);
  const statusEl = $("[data-lan-status]", section);
  const resetBtn = $("[data-lan-token-reset]", section);
  const revokeBtn = $("[data-lan-token-revoke]", section);
  const onceBox = $("[data-lan-token-once]", section);

  function clearOnceToken() {
    onceBox.innerHTML = "";
    onceBox.hidden = true;
  }

  function showOnceToken(token) {
    onceBox.hidden = false;
    onceBox.innerHTML =
      `<p class="warning-text">${h(t("Shown once only. Copy now and store securely."))}</p>` +
      `<pre data-lan-token-value style="user-select:all;word-break:break-all;white-space:pre-wrap;margin:8px 0">${h(token)}</pre>` +
      `<div style="display:flex;flex-wrap:wrap;gap:8px">` +
      `<button type="button" class="primary" data-lan-token-copy>${h(t("Copy token"))}</button>` +
      `<button type="button" data-lan-token-dismiss>${h(t("Dismiss"))}</button>` +
      `</div>`;
    $("[data-lan-token-copy]", onceBox).onclick = () =>
      action($("[data-lan-token-copy]", onceBox), async () => {
        if (!navigator.clipboard?.writeText) {
          notify(t("Clipboard unavailable. Copy the token manually before dismissing."), true);
          return;
        }
        try {
          await navigator.clipboard.writeText(token);
          notify(t("LAN token copied."));
        } catch {
          notify(t("Clipboard unavailable. Copy the token manually before dismissing."), true);
        }
      });
    $("[data-lan-token-dismiss]", onceBox).onclick = () => clearOnceToken();
    applyTranslations(onceBox);
  }

  toggle.onchange = () => {
    const nextEnabled = toggle.checked;
    action(toggle, async () => {
      try {
        const result = await api("lan-set", { enabled: nextEnabled });
        await ctx.refresh();
        if (result && result.runtimeRunning && result.restarted === false) {
          notify(t("LAN setting saved; restart local runtime to apply."));
        } else {
          notify(t(nextEnabled ? "LAN sharing enabled." : "LAN sharing disabled."));
        }
      } catch (error) {
        toggle.checked = !nextEnabled;
        throw error;
      }
    });
  };

  resetBtn.onclick = () =>
    action(resetBtn, async () => {
      const source = currentLan.lanTokenSource || "none";
      if (
        source === "hash" &&
        !(await confirm(
          t("Generate / Reset LAN Token"),
          t("Generating a new LAN token replaces any previously stored token and immediately invalidates older tokens."),
          t("Generate"),
        ))
      ) {
        return;
      }
      const result = await api("lan-token-reset", {});
      if (result?.token) showOnceToken(result.token);
      await ctx.refresh();
    });

  revokeBtn.onclick = async () => {
    try {
      await action(revokeBtn, async () => {
        const source = currentLan.lanTokenSource || "none";
        if (source === "env") {
          notify(t("Managed by environment variable; cannot revoke from settings."), true);
          return;
        }
        if (
          !(await confirm(
            t("Revoke LAN Token"),
            t("Revoking removes the stored LAN token hash and immediately blocks LAN clients using it."),
            t("Revoke"),
          ))
        ) {
          return;
        }
        await api("lan-token-revoke", {});
        clearOnceToken();
        await ctx.refresh();
        notify(t("LAN token revoked."));
      });
    } finally {
      syncRevokeButton();
    }
  };

  let remoteDisabled = false;

  function syncRevokeButton() {
    const source = currentLan.lanTokenSource || "none";
    toggle.disabled = remoteDisabled;
    resetBtn.disabled = remoteDisabled;
    revokeBtn.disabled = remoteDisabled || source === "none" || source === "env";
    revokeBtn.title = source === "env"
      ? t("Managed by environment variable; cannot revoke from settings.")
      : "";
  }

  function update(lan = {}, remote = {}) {
    currentLan = lan || {};
    remoteDisabled = remote?.mode === "remote";
    toggle.checked = Boolean(currentLan.lanConfigured ?? currentLan.lanEnabled);
    statusEl.innerHTML = pairs(lanRows(currentLan, t));
    syncRevokeButton();
  }

  applyTranslations(section);
  update();
  return { update, clearOnceToken };
}
