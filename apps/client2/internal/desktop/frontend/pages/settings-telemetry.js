import { $, h, action, panel } from "../ui/core.js";
import { t } from "../ui/i18n.js";

export function telemetryPanel(root, ctx) {
const section = document.createElement("section");
section.className = "section-gap";
section.innerHTML = panel(t("Usage Telemetry"),
`<div class="setting-row"><div><strong>${h(t("Share anonymous usage data"))}</strong><p>${h(t("Help improve Respire by sharing feature usage and time spent in views. Enabled by default."))}</p></div><input type="checkbox" data-pref="telemetryEnabled" aria-label="${h(t("Share anonymous usage data"))}"></div>` +
`<div class="panel-body"><button type="button" data-telemetry-preview>${h(t("Preview telemetry"))}</button></div>`);
root.append(section);
$("[data-telemetry-preview]", section).addEventListener("click", (event) => action(event.currentTarget, async () => {
const response = await fetch("/api/telemetry-preview");
if (!response.ok) throw new Error(t("Telemetry preview unavailable"));
const preview = await response.json();
if (!root.isConnected || document.querySelector("dialog.telemetry-preview-dialog[open]")) return;
const dialog = document.createElement("dialog");
dialog.className = "dialog telemetry-preview-dialog";
dialog.innerHTML = `<header class="dialog-heading"><h2>${h(t("Telemetry preview"))}</h2></header><div class="dialog-body"><p>${h(t("Enabled"))}: ${h(t(preview.enabled ? "Yes" : "No"))}</p><p>${h(t("Endpoint"))}: ${h(preview.endpoint)}</p><pre></pre></div><footer><button type="button">${h(t("Close"))}</button></footer>`;
const body = $(".dialog-body", dialog); body.style.maxBlockSize = "55vh"; body.style.overflow = "auto";
$("pre", dialog).textContent = JSON.stringify(preview.payload, null, 2);
const close = () => { dialog.close(); dialog.remove(); };
$("button", dialog).onclick = close;
dialog.oncancel = (event) => { event.preventDefault(); close(); };
document.body.append(dialog);
dialog.showModal();
}));
return { update() { $("[data-pref]", section).checked = ctx.desktop?.preferences?.telemetryEnabled !== false; } };
}
