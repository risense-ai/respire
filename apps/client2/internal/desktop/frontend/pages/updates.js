import { h, api, action, notify, panel, pairs } from "../ui/core.js";
import { t } from "../ui/i18n.js";

export function updates(root, ctx) {
  let snapshot = {};
  function update() {
    const state = ctx.desktop || {};
    snapshot = state.updates || snapshot;
    const busy = snapshot.updating || state.task?.busy || ["checking", "downloading", "verifying", "installing"].includes(state.clientUpdate?.state);
    const ready = state.clientUpdate?.state === "ready";
    const label = ready ? "Restart & apply" : snapshot.available ? "Update" : "Check for updates";
    root.innerHTML = panel(t("Updates"),
      `<div class="setting-row"><div><strong>${h(t("Auto-Update"))}</strong><p>${h(t("Update Client2, Runtime and CLI together on the stable channel."))}</p></div><input type="checkbox" data-pref="autoUpdate" aria-label="${h(t("Auto-Update"))}" ${state.preferences?.autoUpdate ? "checked" : ""}></div>` +
      pairs([
        [t("Current Version"), `Client2 ${state.version || "—"} / Runtime ${state.health?.runtime_version || state.installed?.version || "—"}`],
        [t("Latest Version"), snapshot.latest || state.clientUpdate?.latest || "—"],
      ]) +
      `<div class="panel-body upd-actions"><button class="primary" data-update ${busy ? "disabled" : ""}>${h(t(label))}</button></div>` +
      (snapshot.error || state.clientUpdate?.error || state.task?.error ? `<div class="panel-body form-error">${h(snapshot.error || state.clientUpdate?.error || state.task?.error)}</div>` : ""));
  }
  root.addEventListener("change", (event) => {
    const control = event.target;
    if (control.dataset.pref !== "autoUpdate") return;
    action(control, async () => {
      await ctx.savePreferences({ autoUpdate: control.checked });
      notify(t("Saved"));
    });
  });
  root.addEventListener("click", (event) => {
    const button = event.target.closest("[data-update]");
    if (!button) return;
    action(button, async () => {
      if (snapshot.available || ctx.desktop?.clientUpdate?.state === "ready") {
        await api("updates/apply", {});
      } else {
        snapshot = await api("updates/check", {});
      }
      await ctx.refresh();
      update();
    });
  });
  update();
  return { update, refresh: update };
}
