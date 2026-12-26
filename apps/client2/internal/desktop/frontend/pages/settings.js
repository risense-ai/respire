import { messages as i18nMessages } from "../ui/i18n/messages.js";
import {
$,
all,
h,
raw,
api,
execute,
action,
notify,
summary,
panel,
pairs,
resultView,
select,
} from "../ui/core.js";
import { heading } from "./overview.js";
import { storagePanel } from "./storage.js";
import { proxyRows } from "../ui/proxy.js";
import { lanPanel } from "./settings-lan.js";
import { telemetryPanel } from "./settings-telemetry.js";
import { currentLanguage, t } from "../ui/i18n.js";

function setting(label, description, control) {
return `<div class="setting-row"><div><strong>${h(label)}</strong><p>${h(description)}</p></div>${control}</div>`;
}
function segmentedFromSelect(markup, prefName) {
const options = [...String(markup).matchAll(/<option\s+value="([^"]*)">([^<]*)<\/option>/g)];
if (!options.length) return markup;
return `<div class="segmented" role="radiogroup" data-pref-group="${h(prefName)}">${options
.map(([, val, label]) => `<button type="button" role="radio" data-pref-opt="${h(val)}" aria-checked="false">${h(label)}</button>`)
.join("")}</div>`;
}
export function settings(root, ctx) {
let initialized = false,
agentAttempted = false,
savedWorkspace;
root.innerHTML =
heading(i18nMessages.mdf3d58c7d84b85f2, i18nMessages.m1a1ca5761657ed17) +
panel(
i18nMessages.m86a63f23a076b11e,
setting(
i18nMessages.m788db1cfec2a3db5,
i18nMessages.m236fdfb8b6db3d84,
segmentedFromSelect(i18nMessages.me24cfa06d6d99885, "theme"),
) +
setting(
i18nMessages.mfaa2f2ed67357847,
i18nMessages.m10e696d534030dd1,
segmentedFromSelect(i18nMessages.mf955d1db67ab37c6, "layout"),
) +
setting(
i18nMessages.m9f6fee1aba17a565,
i18nMessages.mf8df890cf9e92109,
segmentedFromSelect(i18nMessages.m9db37385555efad4, "language"),
),
) +
panel(
i18nMessages.m56410fc65314dfb5,
setting(
i18nMessages.mc96aebea8f89badd,
i18nMessages.md856dc96a4b10180,
i18nMessages.m63dc784dc4534205,
),
) +
panel(
i18nMessages.m97b31b5d63f57e51,
setting(
i18nMessages.m5e84ea61e8386af7,
i18nMessages.m2730e94e472c575a,
i18nMessages.m1105c0d59ee97fd1,
) + `<div class="panel-body" data-proxy></div>`,
) +
panel(
i18nMessages.mbe10054ab72d8092,
`<form data-runtime class="panel-body stack"><div class="form-grid">${select(
"workspace",
i18nMessages.m966cfe3f0c0fef25,
[
["normal", i18nMessages.m296de0e31f8c22d9],
["readonly", i18nMessages.m3b5ec3533b0e4485],
["off", i18nMessages.m8d12fc0d4eb26021],
],
"normal",
)}${i18nMessages.mf34040eb1db0f811}`,
) +
panel(t("Local paths"), `<div class="panel-body" data-paths></div>`) +
panel(
i18nMessages.m52d25a9e30ba94f1,
`${i18nMessages.m08170f4034fdb980}`,
);
root.addEventListener("change", (event) => {
const control = event.target;
if (control.dataset.pref)
action(control, async () => {
if (control.dataset.pref === "language") {
await ctx.changeLanguage(control.value);
return;
}
await ctx.savePreferences({
[control.dataset.pref]:
control.type === "checkbox" ? control.checked : control.value,
});
if (control.dataset.pref === "proxyMode") await ctx.refresh();
notify(i18nMessages.mbd03c0aad701a8ca);
});
if (control.hasAttribute("data-autostart"))
action(control, async () => {
try {
await api("autostart", { enabled: control.checked });
notify(i18nMessages.me42a689a9f762502);
} catch (error) {
control.checked = !control.checked;
throw error;
}
});
});
root.addEventListener("click", (event) => {
const button = event.target.closest("button");
if (!button) return;
const prefGroup = button.closest("[data-pref-group]");
if (prefGroup && button.dataset.prefOpt !== undefined) {
const pref = prefGroup.dataset.prefGroup;
const val = button.dataset.prefOpt;
const previous = all("[data-pref-opt]", prefGroup).map((b) => [
b,
b.getAttribute("aria-checked"),
]);
all("[data-pref-opt]", prefGroup).forEach((b) =>
b.setAttribute("aria-checked", String(b === button)),
);
action(button, async () => {
try {
if (pref === "language") {
await ctx.changeLanguage(val);
return;
}
await ctx.savePreferences({ [pref]: val });
notify(i18nMessages.mbd03c0aad701a8ca);
} catch (error) {
previous.forEach(([b, state]) => b.setAttribute("aria-checked", state));
throw error;
}
});
return;
}
if (button.hasAttribute("data-wizard-reopen")) {
ctx.openWizard?.();
return;
}
});
$("[data-runtime]", root).addEventListener("submit", (event) => {
event.preventDefault();
action($("[type=submit]", event.target), async () => {
const values = Object.fromEntries(new FormData(event.target));
let workspace;
if (values.workspace !== savedWorkspace) {
workspace = summary(await execute("agent_set", {
setting: "workspace_mode=" + values.workspace,
}));
savedWorkspace = workspace.workspace_mode;
$("[name=workspace]", event.target).value = savedWorkspace;
}
if (workspace) {
if (!workspace.runtime_applied) notify(i18nMessages.m0767c6924b7b8802);
else if (workspace.workspace_mode !== "off" && !workspace.store_ready)
notify(i18nMessages.m9be4ddc458b6e714);
else notify(i18nMessages.m9d2bb51e8d033934);
}
await ctx.refresh();
});
});
function update() {
const state = ctx.desktop;
if (!state) return;
if (!initialized) {
all("[data-pref]", root).forEach((node) => {
const value = state.preferences[node.dataset.pref];
if (node.type === "checkbox") node.checked = Boolean(value);
else node.value = value;
});
$("[data-autostart]", root).checked = state.autostart;
initialized = true;
}
all("[data-pref-group]", root).forEach((group) => {
const pref = group.dataset.prefGroup;
const val = pref === "language"
? state.preferences.language || currentLanguage()
: state.preferences[pref] || (pref === "theme" ? "system" : pref === "layout" ? "sidebar" : "ask");
all("[data-pref-opt]", group).forEach((b) =>
b.setAttribute("aria-checked", String(b.dataset.prefOpt === val)),
);
});
if (!agentAttempted) {
agentAttempted = true;
execute("agent_config")
.then((envelope) => {
if (!root.isConnected) return;
const value = summary(envelope);
savedWorkspace = value.workspace_mode || "normal";
$("[name=workspace]", root).value = savedWorkspace;
})
.catch((error) => notify(error.message, true));
}
const channel = $("[data-pref=runtimeChannel]", root);
if (channel) channel.disabled = state.task?.busy;
$("[data-paths]", root).innerHTML = pairs([
[i18nMessages.m210e6097e83a266a, state.root],
[i18nMessages.m38fe89326eb745c7, ctx.status?.summary?.data_dir],
[i18nMessages.m2634666b5faad646, state.endpoint],
]);
$("[data-about-version]", root).innerHTML = pairs([
[i18nMessages.m837bc95767211631, state.version || "—"],
[i18nMessages.m910887705c7a66d2, state.platform || "—"],
]);
const proxy = state.proxy || {};
$("[data-proxy]", root).innerHTML = pairs(proxyRows(proxy));
storage.update();
lan.update(state.lan || {});
telemetry.update();
}
const storage = storagePanel(root, ctx);
const lan = lanPanel(root, ctx);
const telemetry = telemetryPanel(root, ctx);
update();
return {
update,
refresh() {
initialized = false;
agentAttempted = false;
update();
},
};
}

export { updates } from "./updates.js";

export function diagnostics(root, ctx) {
root.innerHTML =
heading(
i18nMessages.m40ff6300f9817deb,
i18nMessages.me9cb2cad7c39d234,
`${i18nMessages.m4933731ec4712d4b}`,
) +
`<div data-result></div>` +
panel(
i18nMessages.m82479cb6ca73042d,
`${i18nMessages.m3758ff4ad78f5824}`,
);
function update() {
if (!ctx.desktop) return;
$("[data-connection]", root).innerHTML = pairs([
["RPC", ctx.desktop.endpoint],
[i18nMessages.m7603b8958dba6bc5, ctx.desktop.root],
[i18nMessages.ma5574109f0208e89, ctx.desktop.connected ? i18nMessages.m5be0323e8adcaeae : i18nMessages.m3d52574ce1500561],
[i18nMessages.m0bc1fb72ae1be5c5, ctx.statusError || i18nMessages.m484d55613910eb8c],
]);
$("[data-health]", root).textContent = raw(ctx.desktop.health || {});
}
$("[data-doctor]", root).addEventListener("click", (event) =>
action(event.currentTarget, async () => {
let value;
try {
value = await execute("doctor");
} catch (error) {
if (!error.envelope) throw error;
value = error.envelope;
}
if (root.isConnected)
$("[data-result]", root).innerHTML = resultView(i18nMessages.m7c5569c38a3c03db, value);
}),
);
$("[data-diagnostic-export]", root).addEventListener("click", (event) =>
action(event.currentTarget, async () => {
const path = await api("file-dialog", { kind: "diagnostics-export" });
if (!path) return;
await api("diagnostics-export", { path });
notify(i18nMessages.m770bd0f9d7a9d22a);
}),
);
update();
return { update, refresh: update };
}
