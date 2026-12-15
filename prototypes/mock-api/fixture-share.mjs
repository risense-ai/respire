import { gunzipSync } from "node:zlib";

export function handleShareImportRoute({ key, body, items, ok, create, problem }) {
  const isImport = key.endsWith("/import");
  const allowed = isImport ? ["payload", "parent", "title", "force", "space_id"] : ["payload", "title", "space_id"];
  if (!body || typeof body !== "object" || Array.isArray(body) || Object.keys(body).some(k => !allowed.includes(k))) {
    problem(400, "invalid_request", "Invalid share import request.");
  }
  if (typeof body.payload !== "string" || !body.payload.trim()) problem(400, "invalid_request", "Supply a share payload.");
  if (isImport && body.force !== undefined && typeof body.force !== "boolean") problem(400, "invalid_request", "Invalid force flag.");
  for (const k of ["parent", "title", "space_id"]) {
    if (body[k] !== undefined && typeof body[k] !== "string") problem(400, "invalid_request", `Invalid ${k}.`);
  }
  const rawPayload = body.payload.trim();
  let parsed;
  try { parsed = JSON.parse(rawPayload); } catch { parsed = undefined; }
  if (!parsed || typeof parsed !== "object") {
    const beginMark = "-----BEGIN respire SHARE-----";
    const endMark = "-----END respire SHARE-----";
    const begin = rawPayload.indexOf(beginMark);
    const end = begin >= 0 ? rawPayload.indexOf(endMark, begin + beginMark.length) : -1;
    const window = (begin >= 0 && end > begin) ? rawPayload.slice(begin + beginMark.length, end) : rawPayload;
    const shareMatch = window.match(/1MEMSHARE1:([A-Za-z0-9+/=\s]+)/);
    if (!shareMatch) problem(400, "invalid_request", "Invalid share payload.");
    try {
      parsed = JSON.parse(gunzipSync(Buffer.from(shareMatch[1].replace(/\s+/g, ""), "base64"), { maxOutputLength: 16 * 1024 * 1024 }).toString("utf8"));
    } catch { problem(400, "invalid_request", "Invalid share payload."); }
  }
  if (!parsed || parsed.v !== 1 || typeof parsed.kind !== "string" || !Array.isArray(parsed.items) || parsed.items.length === 0) problem(400, "invalid_request", "Invalid share payload.");
  for (const k of ["root_title", "created_at", "device", "source_user"]) {
    if (parsed[k] !== undefined && typeof parsed[k] !== "string") problem(400, "invalid_request", `Invalid share payload ${k}.`);
  }
  for (const it of parsed.items) {
    if (!it || typeof it !== "object" || Array.isArray(it)) problem(400, "invalid_request", "Invalid share item.");
    if (typeof it.id !== "string" || !it.id || typeof it.content !== "string") problem(400, "invalid_request", "Invalid share item fields.");
    for (const k of ["title", "kind", "parent_id", "importance", "created_at", "updated_at", "supersedes", "superseded_by"]) {
      if (it[k] !== undefined && typeof it[k] !== "string") problem(400, "invalid_request", `Invalid share item ${k}.`);
    }
    for (const k of ["tags", "see_also"]) {
      if (it[k] !== undefined && (!Array.isArray(it[k]) || it[k].some(v => typeof v !== "string"))) problem(400, "invalid_request", `Invalid share item ${k}.`);
    }
  }
  const rootTitle = (typeof body.title === "string" && body.title.trim()) ? body.title.trim() : String(parsed.root_title || "Imported");
  if (!isImport) {
    const chars = parsed.items.reduce((n, it) => n + [...String(it.content || "")].length, 0);
    const candidates = items.filter(m => m.title && rootTitle && m.title.toLowerCase().includes(rootTitle.toLowerCase())).slice(0, 5)
      .map(m => ({ id: m.id, short_id: m.id.slice(0, 8), title: m.title, score: 0.85, suggest: "same-topic/merge" }));
    return ok({ root_title: rootTitle, count: parsed.items.length, chars, from: String(parsed.device || "mock"), candidates, hint: "share-import" });
  }
  let parent = "";
  if (typeof body.parent === "string" && body.parent.trim()) {
    const needle = body.parent.trim();
    const exact = items.find(m => m.id === needle);
    const hits = exact ? [exact] : items.filter(m => m.id.startsWith(needle));
    if (!hits.length) problem(404, "memory_not_found", "Parent memory not found.");
    if (hits.length > 1) problem(409, "ambiguous_prefix", "Parent prefix matches multiple memories.");
    parent = hits[0].id;
  }
  if (!body.force && !parent && parsed.items.some(it => items.some(m => m.title && m.title === it.title))) {
    problem(409, "share_import_conflict", "Same-topic memory exists.");
  }
  const active = parsed.items.filter(it => String(it.content || "").trim());
  const oldIndex = new Map();
  const validKinds = new Set(["context", "decision", "preference", "task", "emotion", "time", "skill", "knowledge", "hypothesis", "reflection", "self"]);
  for (const it of active) {
    if (typeof it.id !== "string" || !it.id) problem(400, "invalid_request", "Invalid share payload item id.");
    if (oldIndex.has(it.id)) problem(400, "invalid_request", "Duplicate id in share payload.");
    if (!validKinds.has((it.kind ?? "").trim().toLowerCase())) problem(400, "invalid_request", "Unknown imported memory kind.");
    if ((Array.isArray(it.see_also) && it.see_also.includes(it.id)) || it.supersedes === it.id || it.superseded_by === it.id || (it.supersedes && it.supersedes === it.superseded_by)) {
      problem(400, "invalid_request", "Invalid share memory relation.");
    }
    oldIndex.set(it.id, it);
  }
  for (const it of active) {
    const chain = new Set();
    let cur = it;
    while (cur) {
      if (chain.has(cur.id)) problem(400, "invalid_request", "Share payload parent chain contains a cycle.");
      chain.add(cur.id);
      cur = cur.parent_id ? oldIndex.get(cur.parent_id) : undefined;
    }
  }
  const createdByOld = new Map();
  let reattached = 0, orphaned = 0;
  while (createdByOld.size < active.length) {
    for (const it of active) {
      if (createdByOld.has(it.id)) continue;
      const hasInternalParent = Boolean(it.parent_id && oldIndex.has(it.parent_id));
      if (hasInternalParent && !createdByOld.has(it.parent_id)) continue;
      let attachId = parent || undefined;
      if (hasInternalParent) {
        attachId = createdByOld.get(it.parent_id);
        reattached++;
      } else if (it.parent_id) {
        orphaned++;
      }
      const created = create({ title: String(it.title || rootTitle), content: String(it.content), kind: it.kind.trim().toLowerCase(), importance: String(it.importance || "trivial"), parent_id: attachId });
      createdByOld.set(it.id, created.data.id);
    }
  }
  return ok({ root_title: rootTitle, imported: active.length, skipped: parsed.items.length - active.length, reattached, orphaned, parent });
}
