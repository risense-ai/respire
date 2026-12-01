import { messages as i18nMessages } from "../ui/i18n/messages.js";
import { bytes, h, number } from "../ui/core.js";
import { t } from "../ui/i18n.js";
import { CURATED_MODELS, formatModelCombo, MODEL_CARDS, variantFilename } from "./model-kit.js";

export function servingModel(active, inventory) {
  const model = CURATED_MODELS.find(({ id }) => id === active?.model) ||
    MODEL_CARDS.find(({ id }) => id === active?.model);
  const variant = inventory?.variants?.find(({ name }) => name === active?.variant);
  return { title: model?.title || active?.model, dims: model?.dims, context: model?.context,
    filename: variantFilename(variant || { name: active?.variant }), size: variant?.size,
    installed: variant && Boolean(variant.installed && inventory.tokenizer_installed) };
}

export function rpcLatency(timings) {
  const samples = (Array.isArray(timings) ? timings : []).map((timing) => {
    if (!Array.isArray(timing)) return timing;
    const [queued, execution] = timing;
    return Number.isFinite(queued) && Number.isFinite(execution) ? queued + execution : NaN;
  }).filter((value) => Number.isFinite(value) && value >= 0).map((value) => value / 1000);
  const latest = samples.at(-1);
  const average = samples.length ? samples.reduce((sum, value) => sum + value, 0) / samples.length : undefined;
  const plotted = samples.slice(-60);
  const scale = Math.max(1, ...plotted);
  const y = (value) => (23 - value / scale * 22).toFixed(2);
  const points = plotted.length > 1
    ? plotted.map((value, index) => `${(1 + index * 98 / (plotted.length - 1)).toFixed(2)},${y(value)}`).join(" ")
    : `1,${y(latest ?? 0)} 99,${y(latest ?? 0)}`;
  return { latest, average, points };
}

export function statusCells(entries) {
  return entries.map(([label, value]) => `<div><dt>${h(label)}</dt><dd>${h(value)}</dd></div>`).join("");
}

export function progressParts(done, total, { percent, format = number, emptyPercent = 100 } = {}) {
  const measured = Number.isFinite(done) && (total > 0 || (total === 0 && done === 0));
  const ratio = measured ? (total === 0 ? emptyPercent : done / total * 100) : percent;
  const bounded = Number.isFinite(ratio) ? Math.round(Math.max(0, Math.min(100, ratio))) : null;
  const count = measured ? `${format(done)} / ${format(total)}` : Number.isFinite(done) ? format(done)
    : total > 0 ? `${format(done)} / ${format(total)}` : "";
  const display = count && bounded !== null ? `${count} (${bounded}%)` : count || (bounded === null ? "" : `${bounded}%`);
  const bar = measured && total > 0 ? `value="${h(done)}" max="${h(total)}"` : bounded === null ? "" : `value="${bounded}" max="100"`;
  return { measured, display, bar };
}

export function statusProgress(label, done, total, options) {
  const { display, bar } = progressParts(done, total, options);
  return `<div class="progress-label"><span>${h(label)}</span><span>${h(display)}</span></div>
    <progress aria-label="${h(label)}" ${bar}></progress>`;
}

export function renderLiveInference({ active, model, health, status, index, shadow, buildingShadow, servingIndex }) {
  const inference = health?.inference || {};
  const foreground = inference.foreground;
  const background = inference.background;
  const activeCount = (value) => typeof value === "boolean" ? Number(value) : value;
  const foregroundActive = activeCount(foreground?.active ?? inference.active);
  const latency = rpcLatency(health?.rpc?.recent_timing_micros);
  const lane = (active, capacity) => `${number(active)} / ${number(capacity)}`;
  const ms = (value) => value === undefined ? "—" : `${value.toFixed(1)} ms`;
  const activity = foregroundActive > 0 ? i18nMessages.modelForegroundActive
    : active ? i18nMessages.modelOnlineIdle : "—";
  const shadowLabel = buildingShadow ? [
    t(shadow.phase === "switch-diary" ? i18nMessages.modelDiaryShadowIndex : i18nMessages.modelPipelineShadow),
    formatModelCombo({ model: shadow.targetModel, variant: shadow.targetVariant, engine: shadow.targetEngine }),
  ].filter(Boolean).join(" · ") : "";
  return `<section class="panel model-status-card" data-models-live-card>
    <header class="panel-heading"><h2>${h(i18nMessages.modelLiveInference)}</h2><span class="model-live-pill"><span class="dot ${active ? "online" : ""}"></span>1s</span></header>
    <div class="model-status-body">
      <div class="model-status-identity"><strong>${h(model.title || "—")}</strong>
        ${active?.variant ? `<span class="model-badge">${h(active.variant)}</span>` : ""}
        ${active?.engine ? `<span class="model-badge">${h(active.engine.toUpperCase())}</span>` : ""}
        <span class="model-badge ${active ? "current" : ""}"><span>${h(activity)}</span>${foregroundActive > 0 ? ` (${number(foregroundActive)})` : ""}</span>
        ${buildingShadow ? `<span class="model-badge">${h(i18nMessages.modelBuildingShadow)}</span>` : ""}
      </div>
      ${model.dims ? `<p>${number(model.dims)} <span>${h(i18nMessages.modelDims)}</span> · ${number(model.context)} <span>${h(i18nMessages.modelContext)}</span></p>` : ""}
      ${model.filename ? `<p><code>${h(model.filename)}</code> · ${h(bytes(model.size))}</p>` : ""}
      <dl class="model-status-cells">${statusCells([
        [i18nMessages.modelForegroundLane, lane(foregroundActive, foreground?.capacity)],
        [i18nMessages.modelBackgroundLane, lane(activeCount(background?.active), background?.capacity)],
        [i18nMessages.modelQueueLane, number(inference.queued)],
        [i18nMessages.modelWorkerPid, number(inference.worker_pid)],
        [i18nMessages.modelLatencyLatest, ms(latency.latest)],
        [i18nMessages.modelLatencyAvg, ms(latency.average)],
      ])}</dl>
      <svg class="model-latency-sparkline" viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true">
        <polygon class="model-latency-area" points="1,24 ${latency.points} 99,24"/>
        <polyline points="${latency.points}" vector-effect="non-scaling-stroke"/>
      </svg>
    </div>
    <footer class="model-status-footer">
      ${statusProgress(i18nMessages.modelLocalIndex, status.indexed_count, status.local_alive,
        { emptyPercent: 0 })}
      <p class="form-error" data-local-index-error${index?.error ? "" : " hidden"}><strong>${h(i18nMessages.modelLocalIndexError)}</strong> ${h(index?.error || "")}</p>
      ${shadow && servingIndex ? `<p>${h(i18nMessages.modelIncumbentReady)}</p>` : ""}
      ${buildingShadow ? statusProgress(shadowLabel, shadow.done, shadow.total) : ""}
    </footer>
  </section>`;
}
