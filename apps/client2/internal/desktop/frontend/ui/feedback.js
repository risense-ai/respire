import { h, getClientErrors } from "./core.js";
import { t } from "./i18n.js";

const el = (tag, props) => Object.assign(document.createElement(tag), props);

export async function openFeedbackDialog(ctx, opts = {}) {
  if (document.querySelector("dialog.feedback-dialog[open]")) return;
  const dlg = el("dialog", { className: "dialog feedback-dialog" });
  const q = (s) => dlg.querySelector(s), opt = (v, x) => el("option", { value: v, textContent: x });
  let kind = "bug", agents = [], gh = false;
  dlg.innerHTML =
    `<header class="dialog-heading"><h2>${h(t("Report Issue / Feedback"))}</h2><button type="button" class="icon-button" data-fb-close aria-label="${h(t("Close"))}">&times;</button></header>` +
    `<div class="dialog-body feedback-body"><div class="feedback-row"><div class="segmented" role="radiogroup">` +
    `<button role="radio" data-fb-type="bug" aria-checked="true">${h(t("Bug report"))}</button>` +
    `<button role="radio" data-fb-type="feature" aria-checked="false">${h(t("Feature request"))}</button>` +
    `</div><span class="feedback-gh-badge" data-fb-gh>${h(t("Checking..."))}</span></div>` +
    `<label class="feedback-field"><span>${h(t("Description"))}</span><textarea rows="4" data-fb-desc></textarea></label>` +
    `<div class="feedback-checks">` +
    `<label class="feedback-check"><input type="checkbox" data-fb-diag checked /><span>${h(t("Include diagnostics"))}</span></label>` +
    `<label class="feedback-check"><input type="checkbox" data-fb-star /><span>${h(t("Star risense-ai/respire"))}</span></label></div>` +
    `<details class="feedback-preview"><summary>${h(t("Preview diagnostics"))}</summary><pre data-fb-diag-json></pre></details>` +
    `<label class="feedback-field"><span>${h(t("Local AI CLI"))}</span><select data-fb-agent></select></label>` +
    `<p class="feedback-status" data-fb-status role="status" hidden></p></div>` +
    `<footer class="feedback-footer"><button type="button" data-fb-close>${h(t("Cancel"))}</button>` +
    `<button type="button" data-fb-open-gh>${h(t("Open on GitHub"))}</button>` +
    `<button type="button" data-fb-copy>${h(t("Copy Prompt"))}</button>` +
    `<button type="button" class="primary" data-fb-launch disabled>${h(t("Launch AI Assistant"))}</button></footer>`;
  const desc = q("[data-fb-desc]"), sel = q("[data-fb-agent]"), st = q("[data-fb-status]"), go = q("[data-fb-launch]");
  const say = (m, e) => { st.hidden = !m; st.textContent = m || ""; st.dataset.error = !!e; };
  const close = () => { dlg.close?.(); dlg.remove(); };
  dlg.oncancel = (e) => { e.preventDefault(); close(); };
  dlg.onclick = async (e) => {
    const hit = (s) => e.target.closest(s);
    if (e.target === dlg || hit("[data-fb-close]")) return close();
    const tb = hit("[data-fb-type]");
    if (tb) { kind = tb.dataset.fbType; return dlg.querySelectorAll("[data-fb-type]").forEach((b) => b.setAttribute("aria-checked", String(b === tb))); }
    const errs = getClientErrors();
    const p = { issueType: kind, description: desc.value.trim(), includeDiagnostics: q("[data-fb-diag]").checked, allowStar: q("[data-fb-star]").checked, ...(errs.length ? { clientErrors: errs } : {}) };
    try {
      if (hit("[data-fb-copy]")) { await navigator.clipboard.writeText((await ctx.api("feedback-prompt", p))?.prompt || ""); say(t("Prompt copied.")); }
      else if (hit("[data-fb-open-gh]")) { await ctx.api("feedback-open-github", { issueType: kind, description: p.description, includeDiagnostics: p.includeDiagnostics }); say(t("Opened GitHub issue page.")); }
      else if (hit("[data-fb-launch]")) {
        if (!p.description) { desc.focus(); return say(t("Enter a description first."), true); }
        go.disabled = true;
        say(`${t("Launched:")} ${(await ctx.api("feedback-launch", { ...p, agentId: sel.value }))?.agentName || sel.value}`);
      }
    } catch (err) { say(err?.message || t("Action failed."), true); }
    finally { go.disabled = !agents.some((a) => a.available); }
  };
  if (opts.errorMessage) desc.value = opts.errorMessage;
  document.body.append(dlg);
  dlg.showModal?.();
  const d = ctx?.desktop || {}; let snap = { clientVersion: d.version || "", platform: d.platform || "", connected: !!d.connected };
  try { const r = await ctx.api("feedback-context"); if (r) { agents = r.agents || []; gh = !!r.ghAvailable; snap = r.diagnostics || snap; } } catch (e) { say(e?.message || t("Action failed."), true); }
  const errs = getClientErrors(); if (errs.length) snap = { ...snap, clientErrors: errs };
  const b = q("[data-fb-gh]"), av = agents.filter((a) => a.available);
  b.textContent = t(gh ? "GitHub CLI (gh) detected" : "GitHub CLI (gh) not found"); b.dataset.available = gh;
  sel.replaceChildren(...(av.length ? av.map((a) => opt(a.id, a.name)) : [opt("", t("No local AI CLI"))]));
  sel.disabled = go.disabled = !av.length;
  q("[data-fb-diag-json]").textContent = JSON.stringify(snap, null, 2);
}
