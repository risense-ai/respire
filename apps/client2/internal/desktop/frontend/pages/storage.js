import { $, h, api, panel, action } from "../ui/core.js";
import { t } from "../ui/i18n.js";

export function storagePanel(root, ctx) {
  const section = document.createElement("section");
  section.className = "section-gap";
  section.innerHTML = panel(t("Runtime Data Directory"),
    `<div class="panel-body stack"><code data-data-dir></code><div class="actions"><button data-open-data-dir>${h(t("Open Folder"))}</button></div></div>`);
  root.append(section);
  $("[data-open-data-dir]", section).onclick = (event) =>
    action(event.currentTarget, () => api("open-data-dir", {}));
  function update() {
    const dir = ctx.status?.summary?.data_dir;
    $("[data-data-dir]", section).textContent = dir || "—";
    $("[data-open-data-dir]", section).disabled = !dir;
  }
  update();
  return { update };
}
