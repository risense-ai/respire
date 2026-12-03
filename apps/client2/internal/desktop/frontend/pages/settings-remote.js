import { $, all, h, api, action, confirm, notify, panel, pairs } from "../ui/core.js";
import { applyTranslations, t } from "../ui/i18n.js";

export function remoteRows(remote = {}, tr = t) {
  const mode = remote.mode === "remote" ? "remote" : "local";
  const rows = [[tr("Runtime mode"), mode === "remote" ? tr("Remote Runtime") : tr("Local Runtime")]];
  if (mode !== "remote") return rows;
  rows.push(
    [tr("Remote URL"), remote.remoteUrl || "—"],
    [tr("Remote token"), remote.tokenConfigured ? tr("Saved in OS keyring") : tr("Not configured")],
    [tr("Connection"), remote.connected ? tr("Connected") : tr("Disconnected")],
  );
  if (remote.lastError) rows.push([tr("Last error"), remote.lastError]);
  return rows;
}

export function remotePanel(root, ctx) {
  let currentRemote = { mode: "local" };
  let activeMode = "local";
  const section = document.createElement("section");
  section.className = "section-gap";
  section.dataset.remotePanel = "1";
  section.innerHTML = panel(
    "Remote Runtime",
    `<div class="setting-row"><div><strong>${h("Connection mode")}</strong><p>${h("Connect to the local Runtime or manage a LAN Runtime by URL and token.")}</p></div>` +
      `<div class="segmented" role="radiogroup" data-remote-mode-group>` +
      `<button type="button" role="radio" data-remote-mode-opt="local" aria-checked="true">${h("Local Runtime")}</button>` +
      `<button type="button" role="radio" data-remote-mode-opt="remote" aria-checked="false">${h("Remote Runtime")}</button>` +
      `</div></div>` +
      `<form class="panel-body stack" data-remote-form hidden>` +
      `<label>${h("Remote URL")}<input type="url" name="remoteUrl" data-remote-url placeholder="http://192.168.1.10:15169" autocomplete="off" spellcheck="false"></label>` +
      `<label>${h("LAN token")}<input type="password" name="token" data-remote-token placeholder="${h("Leave blank to keep saved keyring token")}" autocomplete="new-password" spellcheck="false"></label>` +
      `<div style="display:flex;flex-wrap:wrap;gap:8px">` +
      `<button type="submit" class="primary" data-remote-save>${h("Save & Connect")}</button>` +
      `<button type="button" data-remote-token-clear>${h("Clear Saved Token")}</button>` +
      `</div></form>` +
      `<div class="panel-body" data-remote-status></div>` +
      `<p class="panel-body warning-text" data-remote-host-notice hidden>${h("Host-local controls (start/stop, storage directory, and local LAN sharing) are disabled in Remote Runtime mode.")}</p>`,
  );
  root.append(section);

  const form = $("[data-remote-form]", section);
  const urlInput = $("[data-remote-url]", section);
  const tokenInput = $("[data-remote-token]", section);
  const clearBtn = $("[data-remote-token-clear]", section);
  const statusEl = $("[data-remote-status]", section);
  const noticeEl = $("[data-remote-host-notice]", section);

  function syncModeButtons(mode) {
    activeMode = mode === "remote" ? "remote" : "local";
    for (const btn of all("[data-remote-mode-opt]", section)) {
      btn.setAttribute("aria-checked", String(btn.dataset.remoteModeOpt === activeMode));
    }
    form.hidden = activeMode !== "remote";
  }

  for (const btn of all("[data-remote-mode-opt]", section)) {
    btn.onclick = () => {
      const next = btn.dataset.remoteModeOpt;
      if (next === "local" && currentRemote.mode === "remote") {
        action(btn, async () => {
          const payload = { mode: "local" };
          if (currentRemote.remoteUrl) payload.remoteUrl = currentRemote.remoteUrl;
          await api("remote-config", payload);
          tokenInput.value = "";
          await ctx.refresh();
          notify(t("Switched to Local Runtime mode."));
        });
        return;
      }
      syncModeButtons(next);
    };
  }

  form.onsubmit = (event) => {
    event.preventDefault();
    action($("[data-remote-save]", form), async () => {
      const remoteUrl = urlInput.value.trim();
      if (!remoteUrl) { notify(t("Enter a Remote Runtime URL."), true); return; }
      const payload = { mode: "remote", remoteUrl };
      const token = tokenInput.value.trim();
      if (token) payload.token = token;
      const result = await api("remote-config", payload);
      tokenInput.value = "";
      await ctx.refresh();
      notify(result?.connected === false ? (result.lastError || t("Remote Runtime is unreachable.")) : t("Connected to Remote Runtime."), result?.connected === false);
    });
  };

  clearBtn.onclick = async () => {
    try {
      await action(clearBtn, async () => {
        const remoteUrl = (urlInput.value || currentRemote.remoteUrl || "").trim();
        if (!remoteUrl) { notify(t("Enter a Remote Runtime URL."), true); return; }
        if (!(await confirm(t("Clear Saved Token"), t("Removing the saved remote token from the OS keyring disconnects Remote Runtime requests until a new token is entered."), t("Clear")))) return;
        await api("remote-token-clear", { remoteUrl });
        tokenInput.value = "";
        await ctx.refresh();
        notify(t("Saved remote token cleared."));
      });
    } finally { clearBtn.disabled = !currentRemote.tokenConfigured; }
  };

  function update(remote = {}) {
    currentRemote = remote || { mode: "local" };
    const mode = currentRemote.mode === "remote" ? "remote" : "local";
    if (document.activeElement !== urlInput && currentRemote.remoteUrl !== undefined) {
      if (currentRemote.remoteUrl || mode === "remote") urlInput.value = currentRemote.remoteUrl || "";
    }
    if (mode === "remote" || !form.hidden && currentRemote.mode === "remote") {
      syncModeButtons("remote");
    } else if (currentRemote.mode !== "remote" && activeMode !== "remote") {
      syncModeButtons("local");
    }
    clearBtn.disabled = !currentRemote.tokenConfigured;
    noticeEl.hidden = mode !== "remote";
    statusEl.innerHTML = pairs(remoteRows(currentRemote, t));
  }

  applyTranslations(section);
  update();
  return { update };
}
