import { messages as i18nMessages } from "./ui/i18n/messages.js";
import { $, all, h, api, execute, notify, number, rows, recordClientError, setErrorReportHook } from "./ui/core.js";
import { overview } from "./pages/overview.js";
import { memoryWorkspace } from "./memory/workspace.js";
import { diary, localCalendarDay } from "./memory/diary.js";
import { organize } from "./pages/organize.js";
import { sessionImport } from "./pages/session-import.js";
import { models } from "./pages/models.js";
import { activeModelScope, createModelInventory } from "./pages/model-kit.js";
import {
settings,
updates,
diagnostics,
operations,
} from "./pages/settings.js";
import { accounts } from "./pages/accounts.js";
import { restorePendingRecoveryMaterials } from "./pages/authentication.js";
import { injection } from "./pages/injection.js";
import { applyTypography } from "./ui/typography.js";
import { grants } from "./pages/grants.js";
import {
applyTranslations,
currentLanguage,
setLanguage,
t,
} from "./ui/i18n.js";
import { createWizard } from "./onboarding/wizard.js";
import { openFeedbackDialog } from "./ui/feedback.js";
applyTypography();
document.addEventListener("contextmenu", (event) => event.preventDefault());

const definitions = {
overview: [i18nMessages.mfea405f9b01d1416, overview],
memories: [i18nMessages.m7a6335b379b9a161, memoryWorkspace],
diary: [i18nMessages.mfee683550df02f68, diary],
organize: [i18nMessages.mff0934736802c998, organize],
"session-import": [i18nMessages.mc565fe326df60aae, sessionImport],
models: [i18nMessages.mc243416c93c07db7, models],
accounts: [i18nMessages.m36d905ba1af35450, accounts],
injection: ["Agent Integrations", injection],
grants: [i18nMessages.m129727729d8606db, grants],
settings: [i18nMessages.mdf3d58c7d84b85f2, settings],
updates: [i18nMessages.m3055a035f0eb7a8b, updates],
operations: [i18nMessages.mb2db0d03bb7d08ca, operations],
diagnostics: [i18nMessages.m40ff6300f9817deb, diagnostics],
};
const settingsPages = ["settings", "updates", "operations", "diagnostics"];
let current,
view,
refreshing = false;
let themeDropdown = null;
const ctx = {
desktop: null,
status: null,
statusScope: "",
statusError: "",
modelInventory: createModelInventory(() => ctx.desktop),
api,
execute,
notify,
navigate,
refresh,
changeLanguage,
savePreferences,
};
const wizard = createWizard(ctx, {
onFinish: () => route(),
});
ctx.openWizard = () => wizard.show({ reopen: true });
const systemTheme = matchMedia("(prefers-color-scheme: dark)");
function appearance() {
const prefs = ctx.desktop?.preferences || {};
const theme =
prefs.theme || localStorage.getItem("respire-theme") || "system";
const resolved =
theme === "system" ? (systemTheme.matches ? "dark" : "light") : theme;
document.documentElement.dataset.theme = resolved;
$("#brand-icon").src =
resolved === "dark" ? "brand/respire.svg" : "brand/respire-light.svg";
themeDropdown?.set(theme);
document.body.dataset.layout = prefs.layout || "sidebar";
const toggle = $("#layout-toggle");
const title = prefs.layout === "compact" ? i18nMessages.md4b5eee98dcd211f : i18nMessages.ma64997f9e1bcaafe;
toggle.title = t(title);
toggle.setAttribute("aria-label", t(title));
const width = Number(prefs.sidebarWidth) || 0;
document.documentElement.style.setProperty(
"--sidebar-w",
width ? `${width}px` : "",
);
}
appearance();
systemTheme.addEventListener("change", appearance);
async function savePreferences(patch) {
if (!ctx.desktop) throw new Error(i18nMessages.m3dfe86440d25010d);
await api("preferences", patch);
ctx.desktop.preferences = { ...ctx.desktop.preferences, ...patch };
if (patch.theme) localStorage.setItem("respire-theme", patch.theme);
if (patch.language) languageDropdown.set(patch.language);
appearance();
}
async function changeLanguage(value) {
await savePreferences({ language: value });
setLanguage(value);
location.reload();
}
function navigate(page) {
if (wizard.isActive()) return;
location.hash = page;
}
function route() {
if (wizard.isActive()) return;
const [page = "overview", query = ""] = (
location.hash.slice(1) || "overview"
).split("?");
ctx.params = new URLSearchParams(query);
if (!definitions[page]) {
navigate("overview");
return;
}
current = page;
view?.dispose?.();
notify("");
const root = document.createElement("section");
root.className = "view-page";
root.dataset.page = page;
$("#view").replaceChildren(root);
$("#breadcrumb").textContent = definitions[page][0];
const inSettings = settingsPages.includes(page);
if (inSettings) {
const navigation = document.createElement("div");
navigation.className = "tabs";
navigation.setAttribute("role", "navigation");
navigation.setAttribute("aria-label", i18nMessages.mdf3d58c7d84b85f2);
settingsPages.forEach((key) => {
const button = document.createElement("button");
button.type = "button";
button.textContent = definitions[key][0];
button.classList.toggle("active", key === page);
if (key === page) button.setAttribute("aria-current", "page");
button.addEventListener("click", () => navigate(key));
navigation.append(button);
});
root.before(navigation);
}
all("nav [data-page]").forEach((button) => {
const active = button.dataset.page === page ||
(button.dataset.page === "settings" && inSettings);
button.classList.toggle("active", active);
if (active)
button.setAttribute("aria-current", "page");
else button.removeAttribute("aria-current");
});
view = definitions[page][1](root, ctx);
applyTranslations($("#view"));
document.querySelector(".view-scroll").scrollTop = 0;
}
const navCounts = { at: 0, running: false, scope: undefined };
async function refreshNavCounts() {
const scope = activeModelScope(ctx.desktop?.health);
if (scope !== navCounts.scope) {
navCounts.scope = scope;
navCounts.at = 0;
$("#nav-organize-count").textContent = "";
$("#nav-diary-count").textContent = "";
}
if (!ctx.desktop?.connected || navCounts.running) return;
if (Date.now() - navCounts.at < 60000) return;
navCounts.running = true;
navCounts.at = Date.now();
try {
const day = localCalendarDay(new Date());
const diaryEnv = await execute("diary_list", { from: day, to: day });
if (!document.isConnected || scope !== navCounts.scope) return;
$("#nav-diary-count").textContent = number(rows(diaryEnv).length);
} catch {
if (scope === navCounts.scope) $("#nav-diary-count").textContent = "";
} finally {
navCounts.running = false;
}
}
// Keep unchanged refresh labels' text nodes intact, including for accessibility.
// Compare the live DOM rather than cached values so external changes are repaired.
function setRefreshText(element, value) {
  const text = value == null ? "" : `${value}`;
  if (element.textContent !== text) element.textContent = text;
}
async function refresh() {
  if (refreshing) return;
  refreshing = true;
  try {
    ctx.desktop = await api("state");
    appearance();
    $("#connection-dot").classList.toggle("online", ctx.desktop.connected);
    setRefreshText($("#connection-label"), ctx.desktop.connected
      ? t(i18nMessages.m3053ee2f4c18204a)
      : t(i18nMessages.mcef1537a814bdc68));
    setRefreshText($("#client-version"), t(i18nMessages.m477581b84e505d10) + " " + ctx.desktop.version);
    setRefreshText($("#client-platform"), ctx.desktop.platform);
    if (ctx.desktop.connected) {
      const statusScope = `${ctx.desktop.health?.account_id || ""}|${ctx.desktop.health?.instance_id || ""}`;
      try {
        ctx.status = await api("runtime-status");
        ctx.statusScope = statusScope;
        ctx.statusError = "";
      } catch (error) {
        if (ctx.statusScope !== statusScope) {
          ctx.status = null;
          ctx.statusScope = "";
        }
        ctx.statusError = error.message;
      }
    } else {
      ctx.status = null;
      ctx.statusScope = "";
      ctx.statusError = ctx.desktop.connectionError || t(i18nMessages.mcef1537a814bdc68);
    }
    const s = ctx.status?.summary || {};
    setRefreshText($("#nav-memory-count"), number(s.local_alive));
    setRefreshText($("#status-summary"), ctx.desktop.connected
      ? currentLanguage() === "zh"
        ? `${number(s.local_alive)}${i18nMessages.mb744c153d9ad8e8d}${s.workspace || "normal"} · Runtime ${ctx.desktop.health?.bin || "—"}`
        : `${number(s.local_alive)} memories · ${s.workspace || "normal"} · Runtime ${ctx.desktop.health?.bin || "—"}`
      : t(i18nMessages.mcef1537a814bdc68));
    const sync = s.sync_live || {};
    setRefreshText($("#sync-summary"), ctx.statusError
      ? i18nMessages.m23dfe4404e8a5ebe
      : currentLanguage() === "zh"
        ? `${i18nMessages.me0a0d9df9e272b07}${sync.phase || "—"}${i18nMessages.mbcf32fee8dea4af8}${number(sync.pending)}${i18nMessages.m49025184d9da0006}${number(sync.conflicts)}`
        : `Sync ${sync.phase || "—"} · pending ${number(sync.pending)} · conflicts ${number(sync.conflicts)}`);
    view?.update?.();
  } catch (error) {
    notify(error.message, true);
  } finally {
    refreshing = false;
  }
  refreshNavCounts();
}
all("nav [data-page]").forEach((button) =>
button.addEventListener("click", () => navigate(button.dataset.page)),
);
$("#workspace-entry").addEventListener("click", () => navigate("accounts"));
function initDropdown(dropdown, onChange) {
const toggle = $(".dropdown-toggle", dropdown),
menu = $(".dropdown-menu", dropdown),
value = $(".dropdown-value", dropdown);
const options = all("[role=option]", menu);
const close = () => {
menu.hidden = true;
toggle.setAttribute("aria-expanded", "false");
};
const pick = (option) => {
options.forEach((item) =>
item.setAttribute("aria-selected", String(item === option)),
);
value.textContent = option.textContent;
close();
onChange(option.dataset.value);
};
toggle.addEventListener("click", () => {
menu.hidden = !menu.hidden;
toggle.setAttribute("aria-expanded", String(!menu.hidden));
if (!menu.hidden)
(
options.find((item) => item.getAttribute("aria-selected") === "true") ||
options[0]
)?.focus();
});
menu.addEventListener("click", (event) => {
const option = event.target.closest("[role=option]");
if (option) pick(option);
});
menu.addEventListener("keydown", (event) => {
const index = options.indexOf(document.activeElement);
if (event.key === "Escape") {
close();
toggle.focus();
} else if (event.key === "ArrowDown") {
event.preventDefault();
options[Math.min(options.length - 1, index + 1)]?.focus();
} else if (event.key === "ArrowUp") {
event.preventDefault();
options[Math.max(0, index - 1)]?.focus();
} else if (event.key === "Enter" || event.key === " ") {
event.preventDefault();
const option = document.activeElement?.closest("[role=option]");
if (option) pick(option);
}
});
document.addEventListener("click", (event) => {
if (!dropdown.contains(event.target)) close();
});
return {
set(next) {
const option = options.find((item) => item.dataset.value === next);
if (!option) return;
options.forEach((item) =>
item.setAttribute("aria-selected", String(item === option)),
);
value.textContent = option.textContent;
},
};
}
themeDropdown = initDropdown($("#theme-dropdown"), async (value) => {
try {
await savePreferences({ theme: value });
} catch (error) {
notify(error.message, true);
appearance();
}
});
const languageDropdown = initDropdown(
$("#language-dropdown"),
async (value) => {
try {
await changeLanguage(value);
} catch (error) {
notify(error.message, true);
languageDropdown.set(currentLanguage());
}
},
);
$("#layout-toggle").addEventListener("click", async () => {
try {
await savePreferences({
layout:
ctx.desktop.preferences.layout === "compact" ? "sidebar" : "compact",
});
} catch (error) {
notify(error.message, true);
}
});
const SIDEBAR_MIN = 170,
SIDEBAR_MAX = 380;
$("#sidebar-resizer").addEventListener("mousedown", (event) => {
if (document.body.dataset.layout === "compact") return;
event.preventDefault();
document.body.classList.add("resizing");
const apply = (clientX) =>
document.documentElement.style.setProperty(
"--sidebar-w",
`${Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, clientX))}px`,
);
const move = (e) => apply(e.clientX);
const up = (e) => {
window.removeEventListener("mousemove", move);
window.removeEventListener("mouseup", up);
document.body.classList.remove("resizing");
apply(e.clientX);
const width = Math.round(
Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, e.clientX)),
);
savePreferences({ sidebarWidth: width }).catch((error) =>
notify(error.message, true),
);
};
window.addEventListener("mousemove", move);
window.addEventListener("mouseup", up);
});
$("#refresh").addEventListener("click", async () => {
await refresh();
await view?.refresh?.();
});
window.addEventListener("hashchange", () => {
if (wizard.isActive()) {
if (location.hash.slice(1).split("?")[0] !== current)
location.hash = current;
return;
}
route();
});
document.addEventListener("respire-operation", () => poll());
document.addEventListener("respire-runtime-progress", ({ detail: operation }) => {
if (operation.kind === "model_switch" && ctx.status?.summary) {
const active = ["pending", "running"].includes(operation.state);
ctx.status.summary.model_operation = {
id: operation.operation_id, kind: operation.kind, active,
...(operation.progress_percent !== undefined ? { progress_percent: operation.progress_percent } : {}),
...(active && operation.phase ? { phase: operation.phase } : {}),
...(active && operation.done !== undefined ? { done: operation.done } : {}),
...(active && operation.total !== undefined ? { total: operation.total } : {}),
};
} else if (operation.kind !== "model_download") return;
view?.update?.();
});
let translationScheduled = false;
new MutationObserver(() => {
if (translationScheduled) return;
translationScheduled = true;
requestAnimationFrame(() => {
translationScheduled = false;
applyTranslations();
});
}).observe(document.documentElement, {
childList: true,
subtree: true,
characterData: true,
attributes: true,
attributeFilter: ["title", "placeholder", "aria-label"],
});
export function pollIntervalMs(ctx, hidden) {
const status = ctx.status?.summary;
if (!hidden && (ctx.desktop?.task?.busy || status?.retrieval_index?.running ||
status?.retrieval_index?.scheduled || status?.model_operation?.active)) return 3000;
const streaming = ctx.desktop?.health?.capabilities?.includes("sse.operations.v1");
return streaming ? 30000 : hidden ? 15000 : 3000;
}
let pollTimer, uiES, uiLive = false;
function applyUI(p) {
if (!p?.desktop) return;
ctx.desktop = p.desktop;
ctx.status = p.status ?? ctx.status;
ctx.statusScope = p.statusScope ?? ctx.statusScope;
ctx.statusError = p.statusError ?? "";
appearance();
$("#connection-dot").classList.toggle("online", !!ctx.desktop.connected);
setRefreshText($("#connection-label"), ctx.desktop.connected ? t(i18nMessages.m3053ee2f4c18204a) : t(i18nMessages.mcef1537a814bdc68));
setRefreshText($("#client-version"), t(i18nMessages.m477581b84e505d10) + " " + ctx.desktop.version);
setRefreshText($("#client-platform"), ctx.desktop.platform);
const s = ctx.status?.summary || {}, sy = s.sync_live || {};
setRefreshText($("#nav-memory-count"), number(s.local_alive));
setRefreshText($("#status-summary"), ctx.desktop.connected ? currentLanguage() === "zh" ? `${number(s.local_alive)}${i18nMessages.mb744c153d9ad8e8d}${s.workspace || "normal"} · Runtime ${ctx.desktop.health?.bin || "—"}` : `${number(s.local_alive)} memories · ${s.workspace || "normal"} · Runtime ${ctx.desktop.health?.bin || "—"}` : t(i18nMessages.mcef1537a814bdc68));
setRefreshText($("#sync-summary"), ctx.statusError ? i18nMessages.m23dfe4404e8a5ebe : currentLanguage() === "zh" ? `${i18nMessages.me0a0d9df9e272b07}${sy.phase || "—"}${i18nMessages.mbcf32fee8dea4af8}${number(sy.pending)}${i18nMessages.m49025184d9da0006}${number(sy.conflicts)}` : `Sync ${sy.phase || "—"} · pending ${number(sy.pending)} · conflicts ${number(sy.conflicts)}`);
if (p.integrations) document.dispatchEvent(new CustomEvent("respire-integrations", { detail: p.integrations }));
view?.update?.();
}
function startUIStream() {
if (uiES || typeof EventSource === "undefined") return;
try {
uiES = new EventSource("/api/ui-stream");
uiES.addEventListener("ui-state", (e) => { uiLive = true; clearTimeout(pollTimer); try { applyUI(JSON.parse(e.data)); } catch {} });
uiES.onerror = () => { uiLive = false; uiES?.close(); uiES = null; clearTimeout(pollTimer); pollTimer = setTimeout(poll, pollIntervalMs(ctx, document.hidden)); };
} catch { uiLive = false; }
}
async function poll() {
if (uiLive) return;
clearTimeout(pollTimer);
await refresh();
clearTimeout(pollTimer);
if (!uiLive) pollTimer = setTimeout(poll, pollIntervalMs(ctx, document.hidden));
}
function openCloseDialog() {
if (document.querySelector("dialog.close-confirm-dialog[open]")) return;
const dialog = document.createElement("dialog");
dialog.className = "dialog close-confirm-dialog";
dialog.innerHTML =
`<header class="dialog-heading"><h2>${h(t("Close Respire"))}</h2><button type="button" class="icon-button" data-close-cancel aria-label="${h(t("Close"))}">×</button></header>` +
`<div class="dialog-body"><p>${h(t("Choose whether to exit the application or keep it running in the system tray."))}</p><label class="close-remember"><input type="checkbox" data-close-remember /><span>${h(t("Remember my choice (changeable in Settings)"))}</span></label></div>` +
`<footer><button type="button" data-close-cancel>${h(t("Cancel"))}</button><button type="button" data-close-action="tray">${h(t("Minimize to tray"))}</button><button type="button" class="primary" data-close-action="quit">${h(t("Exit process"))}</button></footer>`;
const close = () => {
dialog.close?.();
dialog.remove();
};
dialog.addEventListener("click", async (event) => {
if (event.target === dialog || event.target.closest("[data-close-cancel]")) {
close();
return;
}
const btn = event.target.closest("[data-close-action]");
if (!btn) return;
const choice = btn.dataset.closeAction;
const remember = Boolean(dialog.querySelector("[data-close-remember]")?.checked);
close();
try {
if (remember && ctx.desktop) {
await savePreferences({ closeBehavior: choice });
view?.update?.();
}
await api(choice === "quit" ? "window-quit" : "window-hide", {});
} catch (error) {
notify(error.message, true);
}
});
dialog.addEventListener("cancel", (event) => {
event.preventDefault();
close();
});
document.body.append(dialog);
dialog.showModal?.();
}
window.addEventListener("respire-close-request", openCloseDialog);
$("#feedback-entry")?.addEventListener("click", () => openFeedbackDialog(ctx));
$(".sidebar")?.addEventListener("click", (e) => {
  const btn = e.target.closest("nav button");
  if (!btn) return;
  btn.classList.remove("is-drawing");
  void btn.offsetWidth;
  btn.classList.add("is-drawing");
});
$(".sidebar")?.addEventListener("animationend", (e) => {
  if (e.animationName === "nav-vec-draw") e.target.closest("nav button")?.classList.remove("is-drawing");
});
setErrorReportHook({ label: () => t("Report Issue"), open: (errorMessage) => openFeedbackDialog(ctx, { errorMessage }) });
const onWinErr = (k, m, x) => { recordClientError(k, m, x); notify(m, true); };
window.addEventListener("error", (e) => onWinErr("js", e.message || e.error?.message || "JS error", { path: e.filename || "" }));
window.addEventListener("unhandledrejection", (e) => { const r = e.reason; onWinErr("promise", r?.message || String(r || "Unhandled rejection"), r?.status ? { status: r.status, path: r.path || "" } : {}); });
(async () => {
try {
ctx.desktop = await api("state");
const preferred =
ctx.desktop.preferences?.language ||
localStorage.getItem("respire-language") ||
"";
if (preferred) {
setLanguage(preferred);
languageDropdown.set(preferred);
}
} catch {
const preferred = localStorage.getItem("respire-language");
if (preferred) setLanguage(preferred);
}
route();
const firstPoll = poll();
startUIStream();
try {
await restorePendingRecoveryMaterials(ctx);
} catch (error) {
notify(error.message, true);
}
if (!ctx.desktop || ctx.desktop.preferences?.onboardingCompleted) return;
await firstPoll;
if (ctx.status?.summary?.session?.has_token) return;
wizard.show();
})();
