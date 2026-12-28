import { action, api, h, panel } from "../ui/core.js";
import { currentLanguage } from "../ui/i18n.js";
import { libraryCopy } from "../ui/i18n/library.js";
import { hasLibraryReadiness } from "../ui/readiness.js";

export function libraryNotice(root, ctx) {
  let deferred = false;
  let pending;
  let rejected = false;
  let checkRequired = false;
  let destination;
  let scope;
  let previous = "";

  function update() {
    const summary = ctx.status?.summary || {};
    const health = ctx.desktop?.health;
    const advertised = hasLibraryReadiness(ctx);
    const state = ctx.statusError ? null : summary.readiness;
    const identity = JSON.stringify([health?.instance_id, health?.generation, summary.account_id,
      summary.data_dir, summary.space_id, state?.migration]);
    if (scope !== identity) {
      previous = null;
      rejected = false;
      deferred = false;
      checkRequired = false;
    }
    const target = summary.library_destination;
    const selected = health?.capabilities?.includes("readiness.v1") &&
      !ctx.desktop.lan?.lanEnabled && !health.lan_enabled && summary.store_ready === false &&
      target?.instance_id && target.instance_id === health.instance_id &&
      Number.isSafeInteger(target.generation) && target.generation > 0 && target.generation === health.generation &&
      target.data_dir && target.data_dir === summary.data_dir &&
      (!health.account_id || health.account_id === summary.account_id);
    const canCreate = selected && state?.local === "uninitialized" && state.migration === "unknown" &&
      health.capabilities.includes("library.create.v1");
    const canMigrate = selected && state?.local === "locked" && state.migration === "required" &&
      health.capabilities.includes("library.migrate.v1");
    destination = canCreate || canMigrate ? target : null;
    scope = identity;
    const copy = libraryCopy[currentLanguage()];
    let html = "";
    if (advertised && ctx.desktop?.connected) {
      const retry = `<button data-library="retry">${h(copy.retry)}</button>`;
      const profile = summary.data_dir && !ctx.statusError
        ? `<p>${h(copy.profile)} · <code style="overflow-wrap:anywhere">${h(summary.data_dir)}</code></p>` : "";
      if (pending) {
        const migrating = pending === "migrate";
        html = panel(migrating ? copy.migration : copy.fresh,
          `<p class="panel-body" role="status">${h(migrating ? copy.migrating : copy.creating)}</p>`);
      } else if (canCreate) {
        const controls = checkRequired
          ? `<p role="alert">${h(copy.check)}</p>${retry}`
          : `<div class="actions section-gap">
              <button class="primary" data-library="create">${h(copy.create)}</button>
              <button data-library="later">${h(copy.later)}</button>
            </div>`;
        html = deferred
          ? panel(copy.fresh, "", `<button data-library="resume">${h(copy.resume)}</button>`)
          : panel(copy.fresh, `<div class="panel-body">
              <p>${h(copy.offline)}</p><p>${h(copy.privacy)}</p>${profile}${controls}
            </div>`);
      } else if (state?.migration === "required") {
        const migrationAction = canMigrate && !checkRequired
          ? `<button class="primary" data-library="migrate">${h(copy.migrate)}</button>` : retry;
        const explanation = canMigrate ? copy.consent : copy.pending;
        const problem = rejected ? copy.rejected : copy.uncertain;
        html = deferred
          ? panel(copy.deferred, "", `<button data-library="resume">${h(copy.resume)}</button>`)
          : panel(copy.migration, `<div class="panel-body">
              <p>${h(copy.conversion)}</p>${profile}<p>${h(copy.backup)}</p>
              ${state.local === "locked" && !canMigrate ? `<p role="status" data-library-locked>${h(copy.locked)}</p>` : ""}
              <p class="hint">${h(explanation)}</p>
              ${checkRequired ? `<p role="alert">${h(problem)}</p>` : ""}
              <div class="actions section-gap"><button data-library="later">${h(copy.later)}</button>${migrationAction}</div>
            </div>`);
      } else if (state?.local === "ready" && state.migration === "none") {
        if (!ctx.desktop.preferences?.onboardingCompleted) html = panel(copy.ready, `<div class="panel-body">
          <p>${h(copy.offline)}</p><p>${h(copy.privacy)}</p>${profile}
          <div class="actions section-gap"><button class="primary" data-library="open">${h(copy.open)}</button></div>
        </div>`);
      } else {
        html = panel(copy.unknown, `<div class="panel-body"><p>${h(copy.hold)}</p>${profile}${retry}</div>`);
      }
    }
    if (previous !== html) {
      root.innerHTML = html;
      previous = html;
    }
    return Boolean(html);
  }

  root.addEventListener("click", event => {
    const button = event.target.closest("[data-library]");
    if (!button) return;
    action(button, async () => {
      switch (button.dataset.library) {
        case "create":
        case "migrate": {
          const confirmed = destination;
          if (!confirmed || pending || checkRequired || !button.isConnected) return;
          pending = button.dataset.library;
          rejected = false;
          checkRequired = true;
          update();
          try {
            await api("library-" + pending, confirmed);
          } catch (error) {
            rejected = error.status === 409;
            // A lost reply may follow a commit. Only refreshed health can open the library.
          }
          try {
            await ctx.refresh();
          } finally {
            pending = null;
            update();
          }
          break;
        }
        case "open":
          await ctx.savePreferences({ onboardingCompleted: true, onboardingStep: "done" });
          ctx.navigate("memories");
          break;
        case "retry":
          await ctx.refresh();
          checkRequired = false;
          update();
          if (button.isConnected) {
            const locked = root.querySelector("[data-library-locked]");
            if (locked) locked.textContent = libraryCopy[currentLanguage()].stillLocked;
          }
          break;
        case "later":
        case "resume":
          deferred = button.dataset.library === "later";
          update();
          break;
      }
    });
  });
  return update;
}
