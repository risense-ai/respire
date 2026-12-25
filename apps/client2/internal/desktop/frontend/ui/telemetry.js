// Best effort only: telemetry must never feed the error-reporting loop.
export function telemetryEvent(ctx, kind, name, dwellSec = 0, open = false) {
  if (!ctx.desktop || ctx.desktop.preferences?.telemetryEnabled === false) return;
  fetch("/api/telemetry-event", {
    method: "POST", keepalive: true,
    headers: { "Content-Type": "application/json", "X-Respire-Client": "1" },
    body: JSON.stringify({ kind, name, dwellSec, open }),
  }).catch(() => {});
}
export function telemetryView(ctx) {
  let name = "", since = 0;
  return (next = "") => {
    if (!ctx.desktop || ctx.desktop.preferences?.telemetryEnabled === false) {
      name = ""; since = 0;
      return;
    }
    if (next === name) return;
    const now = performance.now();
    if (name) telemetryEvent(ctx, "view", name, Math.max(0, Math.floor((now - since) / 1000)));
    name = next;
    since = now;
    if (name) telemetryEvent(ctx, "view", name, 0, true);
  };
}
