export function hasLibraryReadiness(ctx) {
  return ctx.desktop?.health?.capabilities?.includes("readiness.v1") ||
    Object.hasOwn(ctx.status?.summary || {}, "readiness");
}

export function syncBindingTarget(ctx) {
  const health = ctx.desktop?.health;
  const s = ctx.status?.summary;
  const target = s?.sync_binding;
  if (!target || !health?.capabilities?.includes("sync.bind.v1") || !health.capabilities.includes("readiness.v1") ||
      health.lan_enabled || ctx.desktop.lan?.lanEnabled || syncStatus(ctx)?.unknown ||
      s.readiness?.local !== "ready" || s.readiness.migration !== "none" || s.readiness.sync !== "unbound" ||
      !s.session?.has_token || !target.user || !target.server || target.user !== s.session.user ||
      target.account_id !== s.account_id || !/^[a-f0-9]{64}$/.test(target.sync_account_id || "") || !target.space_id || target.space_id !== s.space_id ||
      !target.data_dir || target.data_dir !== s.data_dir || !target.instance_id || target.instance_id !== health.instance_id ||
      !Number.isSafeInteger(target.generation) || target.generation <= 0 || target.generation !== health.generation) return null;
  return target;
}

const labels = {
  ready: "Sync ready",
  locked: "Sync locked",
  unbound: "Sync not linked",
  unavailable: "Sync unavailable",
};

export function syncStatus(ctx) {
  if (!hasLibraryReadiness(ctx)) return null;
  const summary = ctx.status?.summary;
  const readiness = summary?.readiness;
  const account = ctx.desktop?.health?.account_id;
  const missingSnapshot = readiness?.sync === "ready" &&
    (readiness.local !== "ready" || !summary.space_id || !Number.isSafeInteger(summary.sync_live?.pending) ||
      summary.sync_live.pending < 0);
  if (missingSnapshot || summary?.sync_binding_error || !ctx.desktop?.connected || ctx.statusError || !Object.hasOwn(labels, readiness?.sync) ||
      !account || account !== summary.account_id) {
    return { label: "Sync status unknown", blocked: true, unknown: true };
  }
  return {
    label: labels[readiness.sync],
    blocked: readiness.sync !== "ready",
  };
}
