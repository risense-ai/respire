import { messages as i18nMessages } from "../ui/i18n/messages.js";
import { t } from "../ui/i18n.js";
import { $, h, number, panel, metric, execute } from "../ui/core.js";

function withCount(template, count) {
  return t(template).replace("{count}", number(count));
}

function rate(hits, recalls) {
  if (!recalls) return i18nMessages.m301eb7291c894e38;
  return withCount(i18nMessages.statsResultPercentage, Math.round((hits / recalls) * 100));
}

function localDay() {
  const now = new Date();
  const month = String(now.getMonth() + 1).padStart(2, "0");
  const day = String(now.getDate()).padStart(2, "0");
  return `${now.getFullYear()}-${month}-${day}`;
}

function statsRowsMarkup(rows) {
  return rows
    .map(
      (row) =>
        `<tr><td>${h(row.day)}</td><td>${h(number(row.recalls))}</td><td>${h(number(row.hits))}</td><td>${h(number(row.adopted))}</td><td>${h(number(row.good))}</td></tr>`,
    )
    .join("");
}

function openFullStatsModal(rows) {
  const dialog = document.createElement("dialog");
  dialog.className = "dialog wide stats-modal";
  dialog.innerHTML =
    `<header class="dialog-heading"><h2>${h(t("Full Recall Statistics"))}</h2><button type="button" data-close aria-label="${h(t("Close"))}">×</button></header>` +
    `<div class="dialog-body"><div class="stats-table-scroll">${i18nMessages.m21d8457c18e9d4ce}${statsRowsMarkup(rows)}</tbody></table></div></div></div>` +
    `<footer><button type="button" class="primary" data-close>${h(t("Close"))}</button></footer>`;
  const close = () => {
    dialog.close?.();
    dialog.remove();
  };
  dialog.addEventListener("click", (e) => {
    if (e.target === dialog || e.target.closest("[data-close]")) close();
  });
  dialog.addEventListener("cancel", (e) => {
    e.preventDefault();
    close();
  });
  document.body.append(dialog);
  dialog.showModal?.();
}

export function stats(root, ctx) {
  root.innerHTML =
    `${i18nMessages.m88f60133e9cba11a}` +
    `${i18nMessages.m0d12fbc4bf4fa869}`;
  let latestRows = [];
  async function load() {
    const body = $("[data-body]", root);
    if (!ctx.desktop?.connected) {
      body.innerHTML = `${i18nMessages.m7ebcf629491bd81d}`;
      return;
    }
    try {
      const envelope = await execute("query_log", { stats: true, limit: 1 });
      if (!root.isConnected) return;
      const details = envelope?.details || {};
      const hasDaily = Array.isArray(details.daily);
      const daily = hasDaily ? details.daily : [];
      const today = daily.find((row) => row.day === localDay()) || {
        day: localDay(),
        recalls: 0,
        hits: 0,
        adopted: 0,
        good: 0,
      };
      const rows = [...daily].reverse();
      latestRows = rows;
      body.innerHTML =
        `<div class="metrics">${metric(i18nMessages.mfc40a227e904f869, hasDaily ? number(today.recalls) : "-", today.day)}${metric(
          i18nMessages.ma86fba1fab962dad,
          hasDaily ? number(today.hits) : "-",
          hasDaily ? rate(today.hits, today.recalls) : "-",
        )}${metric(i18nMessages.m1ff47789e9e07a55, number(details.total), withCount(i18nMessages.statsEmptyCandidates, details.empty_candidates))}${metric(
          i18nMessages.m7ac21a786368d63f,
          number(details.with_adopted),
          withCount(i18nMessages.statsPositiveFeedback, details.good_total),
        )}</div>` +
        panel(
          i18nMessages.mc5f1c28c0d5f061d,
          !hasDaily
            ? `<p class="empty">${h(i18nMessages.statsDailyUnavailable)}</p>`
            : rows.length
            ? `${i18nMessages.m21d8457c18e9d4ce}${statsRowsMarkup(rows.slice(0, 4))}</tbody></table></div>`
            : `${i18nMessages.m59e5cf8d49cfa93d}`,
          rows.length
            ? `<button type="button" class="amber-btn" data-stats-full-table>${h(t("View Full Stats Table"))} (${h(number(rows.length))})</button>`
            : "",
        );
    } catch (error) {
      if (!root.isConnected) return;
      body.innerHTML = `<div class="panel empty">${h(error.message || i18nMessages.m6aa27f14bff16faa)}</div>`;
    }
  }
  root.addEventListener("click", (event) => {
    if (event.target.closest("[data-stats-full-table]") && latestRows.length) {
      openFullStatsModal(latestRows);
    }
  });
  $("[data-reload]", root).onclick = () => load();
  let connected = Boolean(ctx.desktop?.connected);
  load();
  return {
    refresh: load,
    update() {
      const next = Boolean(ctx.desktop?.connected);
      if (next === connected) return;
      connected = next;
      load();
    },
  };
}
