import { messages as i18nMessages } from "./ui/i18n/messages.js";
import {
$,
h,
number,
api,
execute,
notify,
metric,
} from "./ui/core.js";
import { applyTranslations, setLanguage, currentLanguage } from "./ui/i18n.js";
import { syncStatus } from "./ui/readiness.js";
import { telemetryView } from "./ui/telemetry.js";
document.addEventListener("contextmenu", (event) => event.preventDefault());

const phases = {
idle: i18nMessages.mdae661d17c2dd8f0,
running: i18nMessages.m01679253dade46b3,
ok: i18nMessages.mf28461bb49c85647,
err: i18nMessages.m336e8460fd284629,
scheduled: i18nMessages.m2fcab8f67ceeae3e,
ready: i18nMessages.mb073db9c0bd6f2ed,
failed: i18nMessages.m28384d7afd2e4fa6,
loading: i18nMessages.md04fcbda737fc0c6,
unavailable: i18nMessages.m460b3574e4bdb8ca,
};
const phase = (value) => phases[value] || value || "—";

const state = { desktop: null, status: null, syncing: false };
const trackView = telemetryView(state);
const updateTelemetryView = () => trackView(document.hidden ? "" : "quickpanel");
window.addEventListener("pagehide", () => trackView());
window.addEventListener("pageshow", () => { if (state.desktop) updateTelemetryView(); });
let lastPanelHeight = 0;
let tipTimer = 0;

function showTip(message, error = false) {
clearTimeout(tipTimer);
notify(message, error);
if (message && !error) {
tipTimer = setTimeout(() => notify(""), 3500);
}
}

const systemTheme = matchMedia("(prefers-color-scheme: dark)");
function appearance() {
updateTelemetryView();
const prefs = state.desktop?.preferences || {};
const theme =
prefs.theme || localStorage.getItem("respire-theme") || "system";
const resolved =
theme === "system" ? (systemTheme.matches ? "dark" : "light") : theme;
document.documentElement.dataset.theme = resolved;
$("#brand-icon").src =
resolved === "dark" ? "brand/respire.svg" : "brand/respire-light.svg";
}
systemTheme.addEventListener("change", () => {
appearance();
render();
});

function time(value, unix = false) {
if (!value) return i18nMessages.qpNever;
const parsed = new Date(unix ? Number(value) * 1000 : value);
return Number.isNaN(parsed.getTime()) ? i18nMessages.qpNever
: parsed.toLocaleString(currentLanguage() === "zh" ? "zh-CN" : "en-US", {
year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit",
});
}

function render() {
const availability = syncStatus(state);
const s = availability?.unknown ? {} : state.status?.summary || {},
sync = availability?.blocked ? {} : s.sync_live || {},
index = s.retrieval_index || {},
inference = s.inference || state.desktop?.health?.inference || {};
const connected = Boolean(state.desktop?.connected);
$("#qp-dot").classList.toggle("online", connected);
$("#qp-connection-label").textContent = connected
? `Runtime ${state.desktop.health?.bin || "—"}`
: i18nMessages.mcef1537a814bdc68;
const syncTime = sync.last_success_at || sync.last_sync_at || sync.last_synced_at || s.last_success_at || s.last_sync_at;
const lastSync = syncTime ? time(syncTime) : time(s.sync_scheduler?.last_success_unix, true);
const timeMetric = (label, value) => `<div class="metric qp-time"><span>${h(label)}</span><strong>${h(value)}</strong></div>`;
$("#qp-body").innerHTML = `<div class="qp-metrics">${[
metric(i18nMessages.qpLocalMemories, number(s.local_alive)),
metric(i18nMessages.qpCloudMemories, number(sync.remote_alive)),
metric(i18nMessages.qpPendingSync, number(sync.pending)),
metric(i18nMessages.qpIndexStatus, phase(index.state)),
timeMetric(i18nMessages.qpLastInference, time(inference.last_inference_unix, true)),
timeMetric(i18nMessages.qpLastSync, lastSync),
].join("")}</div>`;
$("#qp-sync").disabled = state.syncing || !connected || Boolean(availability?.blocked);
$("#qp-sync").textContent = state.syncing ? i18nMessages.m4e2238b74ec75987 : i18nMessages.m36e7a43a1c674e50;
applyTranslations();
for (const node of document.querySelectorAll(".qp-metrics .metric strong")) {
const text = node.textContent?.trim();
if (text) node.title = text;
}
fit();
}

function fit() {
const header = $(".qp-header"),
main = $("#qp-body"),
footer = $(".qp-footer");
const zoom =
parseFloat(document.documentElement.style.zoom || "1") || 1;
document.documentElement.style.setProperty("--qp-zoom", String(zoom));
main.style.height = "fit-content";
const natural = main.scrollHeight;
main.style.height = "";
const height = Math.ceil(
(header.offsetHeight + natural + footer.offsetHeight + 6) * zoom,
);
if (height !== lastPanelHeight) {
lastPanelHeight = height;
api("panel-size", { height }).catch(() => {});
}
}

async function refresh() {
try {
state.desktop = await api("state");
appearance();
state.status = state.desktop.connected ? await api("runtime-status") : null;
} catch {
if (syncStatus(state)) state.status = null;
}
render();
}

$("#qp-refresh").addEventListener("click", () => refresh());
$("#qp-open").addEventListener("click", async (event) => {
const button = event.currentTarget;
button.disabled = true;
try {
await api("open-main", {});
} catch (error) {
showTip(error.message, true);
} finally {
button.disabled = false;
}
});
$("#qp-sync").addEventListener("click", async (event) => {
const button = event.currentTarget;
state.syncing = true;
render();
try {
await execute("sync");
showTip(i18nMessages.m678b02618ee73838);
} catch (error) {
showTip(error.message, true);
} finally {
state.syncing = false;
render();
}
await refresh();
});
// Refresh whenever the flyout gains focus (tray click) and poll gently.
window.addEventListener("focus", () => refresh());
window.addEventListener("resize", () => fit());
document.addEventListener("visibilitychange", () => {
if (state.desktop) updateTelemetryView();
if (!document.hidden) refresh();
});
setInterval(() => {
if (!document.hidden) refresh();
}, 3000);

(async () => {
try {
state.desktop = await api("state");
const preferred =
state.desktop.preferences?.language ||
localStorage.getItem("respire-language") ||
"zh";
setLanguage(preferred);
} catch {
setLanguage(localStorage.getItem("respire-language") || "zh");
}
appearance();
await refresh();
updateTelemetryView();
document.fonts?.ready?.then(() => fit());
})();
