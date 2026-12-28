import { messages as i18nMessages } from "../ui/i18n/messages.js";
import {
  $,
  h,
  number,
  rows,
  api,
  execute,
  action,
  notify,
  panel,
  input,
  dialog,
  confirm,
  resultView,
} from "../ui/core.js";
import { syncBindingTarget, syncStatus } from "../ui/readiness.js";
import { t } from "../ui/i18n.js";
import { heading } from "./overview.js";
import { invitationDialog, membersDialog } from "./space-members.js";
import { authenticationPanel, executeAuthentication, recoveryMaterialDialog, libraryLoginDisclosure } from "./authentication.js";

// Routes replace the page, but an account action still belongs to the same app.
const accountActionStates = new WeakMap();

export function accounts(root, ctx) {
  let loading = false,
    attempted = false;
  root.innerHTML =
    heading(
      i18nMessages.m811fcc60bd966d24,
      i18nMessages.m57ea6657ee621869,
    ) +
    "<div data-session></div>" +
    `<div class="grid section-gap">${panel(i18nMessages.ma7c0e7f91ed1f125, i18nMessages.m0c5e66006bc11e9a)}${panel(i18nMessages.m3347e052c0f17434, i18nMessages.m685c9cfffccca9fe)}</div>` +
    '<div data-result class="section-gap"></div>';
  let actionState = accountActionStates.get(ctx);
  if (!actionState) {
    actionState = { pending: new Set(), update: null };
    accountActionStates.set(ctx, actionState);
  }
  const sessionRoot = $("[data-session]", root);
  sessionRoot.innerHTML = panel(
    t("Account & Sync"),
    '<div class="identity-grid">' +
      [
        [i18nMessages.m061246bd31e084a7, "user"],
        [i18nMessages.m301fe1eff85781c2, "token"],
        [i18nMessages.m1c7d92560b920d14, "keys"],
        [i18nMessages.mbdb0c9ab5464a2f4, "dir"],
      ]
        .map(
          ([label, field]) =>
            `<div class="identity-cell"><small>${h(label)}</small><strong data-session-field="${field}"></strong></div>`,
        )
        .join("") +
      "</div>" +
      '<div class="panel-body" data-sync-status role="status" hidden></div>' +
      `<div class="panel-body" data-bind-panel hidden><button class="primary" data-account="bind">${h(t("Link library to sync"))}</button></div>` +
      `${i18nMessages.mb9c67a8667d12b22}` +
      `<div class="panel-body actions"><button data-auth="login">${h(t("Password login"))}</button><button data-auth="register">${h(t("Register account"))}</button></div>` +
      `<form data-sync class="panel-body actions"><label class="checkbox-label"><input name="autosync" type="checkbox">${h(t("Auto sync"))}</label><button data-save-sync type="submit">${h(t("Save"))}</button><button type="button" data-account="sync">${h(t("Sync now"))}</button></form>` +
      `<div class="panel-body stack"><p class="hint">${h(t("Export plaintext JSON from the active account and space. Switch account or space, then import to transfer memories. Diary source files are not included. Keep this file private."))}</p><div class="actions"><button data-account="export">${h(t("Export Memories"))}</button><button data-account="import">${h(t("Import Memories"))}</button></div></div>` +
      `<details class="panel-body"><summary>${h(t("Advanced"))}</summary><form data-server class="stack section-gap">${input("addr", t("Custom Server URL"), "https://api.rsrs.rs", { required: true })}<button data-save-server type="submit">${h(t("Save"))}</button></form><div class="actions section-gap"><button data-auth="reset">${h(t("Change Master Password"))}</button><button data-account="conflicts">${h(t("View sync conflicts"))}</button><button data-auth="forget" class="danger">${h(t("Forget Local Identity"))}</button></div></details>`,
  );
  const syncNotice = $("[data-sync-status]", root);
  const logout = $('[data-account="logout"]', root);
  const legacyLogout = logout.textContent;
  const signOut = t("Sign out of sync");
  const retention = t("Signing out keeps this library and pending changes on this device. Removing a local library is a separate action.");
  let syncScope;
  function update() {
    const availability = syncStatus(ctx);
    const blocked = Boolean(availability?.blocked);
    const s = availability?.unknown ? {} : ctx.status?.summary || {},
      session = s.session || {},
      hasToken = session.has_token || ctx.desktop?.localSessionHasToken === true;
    syncNotice.hidden = !availability;
    const binding = syncBindingTarget(ctx);
    $("[data-bind-panel]", root).hidden = !binding;
    const label = availability ? signOut : legacyLogout;
    if (logout.textContent !== label) logout.textContent = label;
    $('[data-account="keygen"]', root).hidden = Boolean(availability);
    if (availability) {
      const pending = blocked ? undefined : s.sync_live?.pending;
      const local = s.readiness?.local === "ready" && s.space_id ? s.local_alive : undefined;
      const text = [t(availability.label), s.space_id, t("Local memories") + " · " + number(local),
        t("Pending changes") + " · " + number(pending)].filter(Boolean).join(" / ");
      if (syncNotice.textContent !== text) syncNotice.textContent = text;
    }
    const scope = JSON.stringify([s.account_id, s.space_id, s.autosync, blocked]);
    if (scope !== syncScope) {
      syncScope = scope;
      $("[name=autosync]", root).checked = !blocked && s.autosync === true;
    }
    $("[name=autosync]", root).disabled = blocked;
    $("[data-save-sync]", root).disabled = blocked;
    $("[data-save-server]", root).disabled = blocked;
    const values = {
      user: session.user || i18nMessages.m54392fa24b359913,
      token: blocked && hasToken ? t("Session saved") : hasToken ? i18nMessages.m0a01eee1cd371a58 : i18nMessages.mc1f65837307903eb,
      keys: session.has_local_keys ? i18nMessages.m1bd91a7d0c53c936 : i18nMessages.m07564e6524ba73ad,
      dir: s.data_dir ?? "—",
    };
    for (const [field, value] of Object.entries(values)) {
      const target = $(`[data-session-field="${field}"]`, sessionRoot);
      const display = availability?.unknown ? "—" : String(value);
      if (target.textContent !== display) target.textContent = display;
    }
    const disabled = {
      login: false,
      dashboard: false,
      keygen: Boolean(session.has_local_keys),
      keys: !session.has_local_keys,
      logout: !hasToken || Boolean(availability?.unknown),
      bind: !binding,
      sync: blocked,
      conflicts: blocked,
      export: false,
      import: false,
    };
    for (const [kind, unavailable] of Object.entries(disabled)) {
      const button = $(`[data-account="${kind}"]`, root);
      button.disabled = unavailable || actionState.pending.has(kind);
      if (kind === "logout") button.title = ctx.desktop?.localSessionError || "";
    }
  }
  async function accountAction(button, fn) {
    const kind = button.dataset.account;
    if (button.disabled || actionState.pending.has(kind)) return;
    actionState.pending.add(kind);
    try {
      await action(button, async () => {
        actionState.update?.();
        return fn();
      });
    } finally {
      actionState.pending.delete(kind);
      // The initiating page may be gone; restore the current page's controls.
      actionState.update?.();
    }
  }
  async function load() {
    if (loading) return;
    loading = true;
    attempted = true;
    try {
      const vm = await api("accounts-vm");
      const profileResult = vm?.accountsError ? { status: "rejected", reason: Error(vm.accountsError) } : { status: "fulfilled", value: vm?.accounts };
      const spaceResult = vm?.spacesError ? { status: "rejected", reason: Error(vm.spacesError) } : { status: "fulfilled", value: vm?.spaces };
      if (!root.isConnected) return;
      if (profileResult.status === "fulfilled") {
        const profiles = rows(profileResult.value, "accounts");
        $("[data-accounts]", root).className = "";
        $("[data-accounts]", root).innerHTML = profiles.length
          ? `<ul class="clean">${profiles.map((item) => `<li class="row"><div class="row-copy"><strong>${h(item.name)}</strong><small>${h(item.user || item.dir || "")}</small></div>${item.current ? i18nMessages.m2d52f59d92a3504a : `<button data-use="${h(item.name)}${i18nMessages.m4b4e132078ac38ad}`}${item.current || item.name === "main" ? "" : `<button class="danger" data-account-remove="${h(item.name)}">${h(t("Remove account"))}</button>`}</li>`).join("")}</ul>`
          : i18nMessages.m7a8d8a2984c19381;
      } else
        $("[data-accounts]", root).textContent = profileResult.reason.message;
      if (spaceResult.status === "fulfilled") {
        const spaces = rows(spaceResult.value, "spaces");
        $("[data-spaces]", root).innerHTML = spaces.length
          ? `<ul class="clean">${spaces.map((item) => `<li class="row"><div class="row-copy"><strong>${h(item.name)}</strong><small>${h(item.role || item.kind || "")}</small></div>${item.current ? i18nMessages.mcaf22de6f8c631b3 : `<button data-space-use="${h(item.id ? "v1:" + item.id : item.name)}${i18nMessages.m48ab9f10de3bb930}`}${item.is_main || item.current ? "" : `<button class="danger" data-space-remove="${h(item.id ? "v1:" + item.id : item.name)}${i18nMessages.mf2e5d6dbb59fd2c8}`}</li>`).join("")}</ul>`
          : i18nMessages.m28b00c1b72e7fbc1;
      } else $("[data-spaces]", root).textContent = spaceResult.reason.message;
      $("[name=addr]", root).value = ctx.desktop?.serverAddress || "";
      if (ctx.desktop?.serverAddressError) notify(ctx.desktop.serverAddressError, true);
    } catch (error) {
      if (root.isConnected) {
        $("[data-accounts]", root).textContent = error.message;
        $("[data-spaces]", root).textContent = error.message;
      }
    } finally {
      loading = false;
    }
  }
  const commands = {
    sync: "sync",
    conflicts: "sync_conflicts",
  };
  root.addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (!button) return;
    if (button.dataset.use)
      action(button, async () => {
        if (
          !(await confirm(
            i18nMessages.m83fc369772fbeb5e,
            `${i18nMessages.mb4187f649e2e2320}${button.dataset.use}${i18nMessages.m34e97e96b68b52cc}`,
            i18nMessages.meff514b8b83f29ff,
          ))
        )
          return;
        await execute("account_use", { name: button.dataset.use });
        await ctx.refresh();
        await load();
      });
    if (button.dataset.accountRemove)
      action(button, async () => {
        if (!(await confirm(t("Remove account"), t("Remove this saved account and its local library? Export memories first."), t("Remove account")))) return;
        await execute("account_remove", { name: button.dataset.accountRemove });
        await load();
      });
    if (button.dataset.spaceUse)
      action(button, async () => {
        await execute("space_use", { name: button.dataset.spaceUse });
        await ctx.refresh();
        await load();
      });
    if (button.dataset.spaceRemove)
      action(button, async () => {
        if (
          !(await confirm(
            i18nMessages.m74c9530b39883b85,
            `${i18nMessages.m9fad3beb447115a7}${button.dataset.spaceRemove}${i18nMessages.m94565a16c97bcaac}`,
            i18nMessages.m74c9530b39883b85,
          ))
        )
          return;
        await execute("space_remove", { name: button.dataset.spaceRemove });
        await load();
      });
    if (button.dataset.space) {
      const kind = button.dataset.space;
      if (kind === "create" || kind === "join")
        dialog({
          title: kind === "create" ? i18nMessages.m9afb05b80ec154a8 : i18nMessages.m21b1a844ef589335,
          body: input("value", kind === "create" ? i18nMessages.m39d0533d0b209c81 : i18nMessages.mc8b56dca7aed559b, "", {
            required: true,
          }),
          onSubmit: async (value) => {
            await execute(
              kind === "create" ? "space_create" : "space_join",
              kind === "create" ? { name: value.value } : { code: value.value },
            );
            await load();
            await ctx.refresh();
          },
        });
      else
        action(button, async () => {
          if (kind === "members") await membersDialog();
          else invitationDialog();
        });
    }
    if (button.dataset.account)
      accountAction(button, async () => {
        const kind = button.dataset.account;
        if (kind === "bind") {
          const offered = syncBindingTarget(ctx);
          if (!offered) return;
          const target = { ...offered };
          const label = t("Link library to sync");
          const message = [t("Pull cloud changes first, then upload eligible local memories to this account?"),
            target.user, target.server, target.data_dir, target.space_id].join(" · ");
          if (!(await confirm(label, message, label))) return;
          await ctx.refresh();
          const current = syncBindingTarget(ctx);
          if (!root.isConnected || !current || Object.keys(target).some(key => current[key] !== target[key])) {
            throw new Error(t("Sync target changed. Review the account and library again."));
          }
          try {
            const result = await execute("sync_bind", target);
            if (root.isConnected) $("[data-result]", root).innerHTML = resultView(label, result);
          } finally {
            await ctx.refresh();
          }
          return;
        }
        if (commands[kind]) {
          const result = await execute(commands[kind]);
          if (root.isConnected) $("[data-result]", root).innerHTML = resultView(button.textContent, result);
          if (kind === "sync") await ctx.refresh();
          return;
        }
        if (kind === "dashboard") {
          await api("open-dashboard", {});
          return;
        }
        if (kind === "login") {
          const disclosure = libraryLoginDisclosure(ctx);
          if (disclosure && !(await confirm(button.textContent, disclosure, button.textContent))) return;
          notify(i18nMessages.m26d75de37bbed271);
          const result = await executeAuthentication("login");
          if (!recoveryMaterialDialog(result)) notify(i18nMessages.m389103d033d82ba2);
          await ctx.refresh();
          await load();
          return;
        }
        if (kind === "keygen") {
          if (
            !(await confirm(
              i18nMessages.mbe955f267dff1aed,
              i18nMessages.m7a133aae23eb719a,
              i18nMessages.m696325d06ddf10e4,
            ))
          )
            return;
          const result = await execute("keygen");
          if (!recoveryMaterialDialog(result)) notify(i18nMessages.md02a06e0523f7c4b);
          await ctx.refresh();
          await load();
          return;
        }
        if (kind === "keys") {
          const out = await api("file-dialog", { kind: "keys" });
          if (!out) return;
          if (
            !(await confirm(
              i18nMessages.mb9112558e7159f17,
              i18nMessages.mcf90c6146da244e9,
              i18nMessages.m76420433f22d1c80,
            ))
          )
            return;
          await execute("keys_export", { out });
          notify(i18nMessages.ma60acd1ebe1bdae0);
          return;
        }
        if (kind === "logout") {
          const preview = syncStatus(ctx);
          const account = ctx.status?.summary?.account_id;
          if (
            !(await confirm(
              preview ? signOut : i18nMessages.mcb2ee9707e992d59,
              preview ? retention : i18nMessages.m8ccd30facc109584,
              preview ? signOut : i18nMessages.m498e1d59b4d787ee,
            ))
          )
            return;
          if (preview && (syncStatus(ctx)?.unknown || ctx.status?.summary?.account_id !== account)) return;
          await execute("logout");
          await ctx.refresh();
          await load();
          return;
        }
        if (kind === "export" || kind === "import") {
          const path = await api("file-dialog", { kind });
          if (!path) return;
          if (kind === "import" && !(await confirm(i18nMessages.m6313d49468e9ddd2, i18nMessages.m8f3251cb3f7a35d9, i18nMessages.m576d81bb0631b165))) return;
          const result = await execute(kind === "export" ? "memory_export" : "memory_import", { path });
          if (root.isConnected) $("[data-result]", root).innerHTML = resultView(button.textContent, result);
          notify(i18nMessages.md86a3270cf8d5075);
          await ctx.refresh();
        }
      });
  });
  $("[data-server]", root).addEventListener("submit", (event) => {
    event.preventDefault();
    if (syncStatus(ctx)?.blocked) return;
    action($("[type=submit]", event.target), async () => {
      const value = Object.fromEntries(new FormData(event.target));
      await api("account-server-save", { addr: value.addr.trim(), autosync: $("[name=autosync]", root).checked });
      notify(i18nMessages.m203fe077b567bad5);
      await ctx.refresh();
    });
  });
  $("[data-sync]", root).addEventListener("submit", (event) => {
    event.preventDefault();
    if (syncStatus(ctx)?.blocked) return;
    action($("[type=submit]", event.target), async () => {
      await execute("autosync_set", { enabled: $("[name=autosync]", root).checked });
      notify(i18nMessages.m203fe077b567bad5);
      await ctx.refresh();
    });
  });
  authenticationPanel(root, ctx, load);
  actionState.update = update;
  update();
  if (ctx.desktop?.connected) load();
  return {
    update() {
      update();
      if (!attempted && ctx.desktop?.connected) load();
    },
    refresh: load,
    dispose() {
      if (actionState.update === update) actionState.update = null;
    },
  };
}
