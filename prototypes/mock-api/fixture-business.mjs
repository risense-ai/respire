// HTTP-only extensions share the file preview's actual in-memory fixture state.
import { gunzipSync } from "node:zlib";
export function extendFixture(state) {
  const {problem,integer,stamp,config,deleted,queries,queryDetails,reviews,receipts,ops,canAccessOperation} = state;
  let feedbackRevision = 0;
  const journalVersions = new Map();
  const purged = new Set();
  const resortResetBaseline = new Map();
  const importedSessions = new Set();
  const indexedRevisions = new Map();
  const engineState = { engine: "cpu", model: "quantized", revSeq: 1, revision: "1".padStart(64, "0") };
  return function route({key,method,path,url,headers,body,space,items,allItems,diary,grants,challenges,account,currentTime,active,activeEngine,activeModel,startOperation,itemById,text,validateMemory,ok,record,create,update}) {
    const number = (name,fallback,min,max) => integer(url.searchParams.get(name) ?? fallback,min,max,name);
    const unitMin = (fallback) => {
      const raw = url.searchParams.get("min");
      if (raw === null) return fallback;
      const v = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/.test(raw) ? Number(raw) : NaN;
      if (!Number.isFinite(v) || v < 0 || v > 1) problem(400,"invalid_parameter","Invalid min");
      return v;
    };
    const receipt = /^\/v1\/memories\/receipts\/([^/]+)$/.exec(path);
    if (method === "GET" && receipt) {
      const saved = receipts.get(space+"/"+receipt[1]);
      if (!saved || saved.space !== space) problem(404,"receipt_not_found","No committed write in this space.");
      return ok(structuredClone(saved.receipt));
    }
    if (key === "GET /v1/memories/resolve") {
      const prefix = url.searchParams.get("prefix");
      text(prefix,"prefix");
      const matches = items.filter(item=>item.id.startsWith(prefix));
      if (!matches.length) problem(404,"memory_not_found","No memory matches the prefix.");
      if (matches.length !== 1) problem(409,"ambiguous_prefix","Prefix matches multiple memories.");
      return ok({id:matches[0].id});
    }
    if (key === "POST /v1/memories/candidates") {
      text(body.content,"content");
      const words = new Set(body.content.toLowerCase().match(/[\p{L}\p{N}]+/gu));
      const scored = items.map(entry=>({entry,score:[...words].filter(word=>
        (entry.title+" "+entry.content).toLowerCase().includes(word)).length / words.size})).filter(hit=>hit.score > 0);
      scored.sort((a,b)=>b.score-a.score || a.entry.id.localeCompare(b.entry.id));
      return ok({merge:scored,parent:scored.filter(hit=>hit.entry.parent_id === null)});
    }
    if (key === "POST /v1/memories/merge") {
      text(body.content,"content");
      if (!Array.isArray(body.ids) || !body.ids.length || new Set(body.ids).size !== body.ids.length || body.ids.some(id=>typeof id !== "string"))
        problem(400,"invalid_ids","Select distinct exact memory IDs.");
      const sources = body.ids.map(itemById);
      validateMemory(body);
      const selected = new Set(body.ids);
      const survivingParent = start => {
        let parent = start;
        const visited = new Set();
        while (parent && selected.has(parent)) {
          if (visited.has(parent)) problem(409,"tree_cycle","Merge ancestry contains a cycle.");
          visited.add(parent);
          parent = itemById(parent).parent_id;
        }
        return parent ?? null;
      };
      const finalParent = body.parent_id || survivingParent(sources[0].parent_id);
      const moves = items.filter(item=>!selected.has(item.id) && selected.has(item.parent_id)).map(item=>[item,survivingParent(item.parent_id)]);
      const projected = new Map(moves.map(([item,parent])=>[item.id,parent]));
      for (const start of [finalParent,...moves.map(([item])=>item.id)]) {
        const visited = new Set();
        let parent = start;
        while (parent) {
          if (selected.has(parent) || visited.has(parent)) problem(409,"tree_cycle","The merged parent would create a cycle.");
          visited.add(parent);
          parent = projected.has(parent) ? projected.get(parent) : itemById(parent).parent_id;
        }
      }
      const result = create({...body,parent_id:finalParent,title:body.title ?? sources[0].title,category:body.category ?? sources[0].category});
      for (const [item,parent] of moves) {
        item.parent_id = parent;
        record(item,"reparent");
      }
      for (const source of sources) { deleted.add(source.id); record(source,"merge"); }
      return result;
    }
    const retitle = /^\/v1\/memories\/([^/]+)\/retitle$/.exec(path);
    if (method === "POST" && retitle) {
      if (Object.keys(body).some(field=>!["title","operation_id","idempotency_key","expected_scope","space_id"].includes(field)))
        problem(400,"invalid_retitle","Retitle accepts only the title and write intent.");
      text(body.title,"title");
      const input = {title:body.title};
      for (const field of ["operation_id","idempotency_key","expected_scope"]) if (field in body) input[field] = body[field];
      return update(retitle[1],input);
    }
    const lifecycle = /^\/v1\/memories\/([^/]+)\/(restore|purge|promote)$/.exec(path);
    if (method === "POST" && lifecycle) {
      const [,id,action] = lifecycle;
      const item = allItems.find(entry => entry.id === id);
      if (!item || (action !== "purge" && deleted.has(item.id) && purged.has(item.id))) problem(404,"memory_not_found","Unknown memory in this space.");
      if (action === "promote") {
        if (deleted.has(item.id) || !item.parent_id) return ok({id:item.id,new_parent:"",changed:false,reason:"already_root_or_deleted"});
        const grandparent = items.find(entry => entry.id === item.parent_id)?.parent_id ?? "";
        item.parent_id = grandparent || null; record(item,"promote");
        return ok({id:item.id,new_parent:grandparent,changed:true});
      }
      if (action === "restore") {
        if (deleted.delete(item.id)) record(item,"restore");
        return ok({id:item.id,restored:true});
      }
      deleted.add(item.id); purged.add(item.id); record(item,"purge"); return ok({id:item.id,purged:true});
    }
    const chain = /^\/v1\/memories\/([^/]+)\/chain$/.exec(path);
    if (method === "GET" && chain) {
      const depth = number("depth",3,1,3), entry = itemById(chain[1]);
      const ancestors = [], descendants = [], visited = new Set([entry.id]);
      let parent = entry.parent_id;
      while (parent) {
        if (visited.has(parent)) problem(409,"tree_cycle","Memory ancestry contains a cycle.");
        visited.add(parent);
        const item = itemById(parent);
        ancestors.unshift(item);
        parent = item.parent_id;
      }
      let frontier = [entry.id];
      const seen = new Set(frontier);
      for (let level = 0; level < depth; level++) {
        const children = items.filter(item=>frontier.includes(item.parent_id));
        for (const child of children) {
          if (seen.has(child.id)) problem(409,"tree_cycle","Memory descendants contain a cycle.");
          seen.add(child.id);
        }
        descendants.push(...children);
        frontier = children.map(item=>item.id);
      }
      return ok({ancestors,entry,descendants});
    }
    if (key === "GET /v1/tree") {
      const depth = number("depth",3,0,Number.MAX_SAFE_INTEGER);
      const from = url.searchParams.get("from");
      function node(item,remaining,visited = new Set()) {
        if (visited.has(item.id)) problem(409,"tree_cycle","Memory tree contains a cycle.");
        const next = new Set([...visited,item.id]);
        return {id:item.id,title:item.title,kind:item.category,
          children:remaining ? items.filter(child=>child.parent_id === item.id).map(child=>node(child,remaining-1,next)) : []};
      }
      return ok({nodes:(from ? [itemById(from)] : items.filter(item=>!item.parent_id)).map(item=>node(item,depth))});
    }
    if (key === "GET /v1/taxonomy") return ok({categories:[...new Set(items.map(item=>item.category))].sort().map(title=>
      ({title,ai:false,gist:items.filter(item=>item.category === title).length+" fixture memories"}))});
    if (key === "GET /v1/prompt") return ok({instructions:`Use the fixture workspace ${space} (${items.length} active memories). Recall relevant notes and cite their IDs.`});
    if (key === "GET /v1/agent-config") return ok({source:"fixture",...config});
    if (key === "GET /v1/memory-revision") return ok({profile:space,revision:"fixture-rev-"+allItems.reduce((n,m)=>n+(reviews.get(m.id)?.length??0),0)});
    if (key === "GET /v1/doctor") {
      const remote = url.searchParams.get("remote");
      if (remote !== null && !["true","false"].includes(remote)) problem(400,"invalid_parameter","Invalid remote flag.");
      return ok({command:"doctor",status:"ok",summary:{runtime_version:"fixture",scope:"runtime",pass:1,warn:0,fail:0,skip:0,total:1},items:[{name:"store",status:"ok",value:items.length+" entries"}],actions:[],errors:[],details:{remote_checked:remote === "true"}});
    }
    const shortId = s => [...s].slice(0,8).join("");
    const resolveByPrefix = raw => {
      const trimmed = raw.trim().replace(/^#+/,"");
      const exact = items.find(item => item.id === trimmed);
      if (exact) return exact;
      const byTitle = items.filter(item => item.title === trimmed);
      if (byTitle.length === 1) return byTitle[0];
      const p8 = shortId(trimmed);
      const hits = items.filter(item => shortId(item.id) === p8);
      if (!hits.length) problem(404,"memory_not_found","Memory not found.");
      if (hits.length !== 1) problem(409,"ambiguous_prefix","Prefix matches multiple memories.");
      return hits[0];
    };
    const resolveRoot = () => {
      const root = url.searchParams.get("root");
      text(root,"root");
      return resolveByPrefix(root);
    };
    if (key === "GET /v1/materials/book") {
      const root = resolveRoot();
      const chapters = items.filter(item => item.parent_id === root.id).map(d => ({
        id: d.id, title: d.title || d.id.slice(0,8),
        entries: [{id:d.id,title:d.title||d.id.slice(0,8),kind:d.kind||"fact",content:d.content,created_at:d.created_at}]
      }));
      const total_entries = chapters.reduce((n,c) => n + c.entries.length, 0);
      const total_chars = chapters.reduce((n,c) => n + c.entries.reduce((m,e) => m + e.content.length, 0), 0);
      return ok({root:{id:root.id,title:root.title||root.id.slice(0,8)},chapters,total_entries,total_chars});
    }
    if (key === "GET /v1/materials/portrait") {
      const limit = number("limit",10000,1,10000);
      const pick = k => items.filter(i => i.kind === k).slice(0,limit).map(i => ({id:i.id,title:i.title||i.id.slice(0,8),kind:i.kind||k,content:i.content,created_at:i.created_at}));
      return ok({preferences:pick("preference"),decisions:pick("decision"),emotions:pick("emotion"),skills:pick("skill"),top_themes:[],timeline:[],total_entries:items.length});
    }
    if (key === "GET /v1/materials/tree") {
      const root = resolveRoot();
      return ok({node:root.id,count:1,material:`# rsrs subtree material\n\nNode: ${root.id}\nCount: 1\n\n## ${root.title||root.id.slice(0,8)}\n\n${root.content}\n\n`});
    }
    if (key === "GET /v1/memories/export") {
      if (!space) problem(409,"no_active_space","Create a space first.");
      return ok({exported:items.length,items});
    }
    if (key === "GET /v1/memories/share") {
      const root = resolveRoot();
      const children = new Map();
      for (const item of items) {
        if (item.parent_id) {
          const list = children.get(item.parent_id) ?? [];
          list.push(item);
          children.set(item.parent_id, list);
        }
      }
      const subtree = [];
      const seen = new Set();
      const stack = [root];
      while (stack.length) {
        const cur = stack.pop();
        if (seen.has(cur.id)) continue;
        seen.add(cur.id);
        subtree.push(cur);
        const kids = children.get(cur.id) ?? [];
        for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
      }
      const chars = subtree.reduce((n, item) => n + [...item.content].length, 0);
      const payload = JSON.stringify({v:1,kind:"subtree",root_title:root.title||root.id.slice(0,8),items:subtree.map(i=>({id:i.id,kind:i.kind||"context",parent_id:i.parent_id||"",title:i.title,content:i.content}))});
      const prompt = `Share ${root.title||root.id.slice(0,8)} (${subtree.length} items):\n${payload}`;
      return ok({root:root.title||root.id.slice(0,8),count:subtree.length,chars,prompt_chars:[...prompt].length,prompt,payload});
    }
    if (key === "GET /v1/organize/duplicates") {
      const min = unitMin(0.6);
      const top = number("top",30,1,100);
      const roots = items.filter(item => !item.parent_id).length;
      const orphans = items.filter(item => !item.parent_id && !items.some(c => c.parent_id === item.id)).length;
      const clusters = items.length > 1 && 0.95 >= min ? [{members:items.slice(0,2).map(m=>({id:m.id,title:m.title,date:m.created_at.slice(0,10),depth:0}))}].slice(0,top) : [];
      return ok({total:items.length,roots,orphans,max_depth:1,clusters,settled:0});
    }
    if (key === "GET /v1/organize/tree-cure") {
      unitMin(0);
      number("top",50,1,100);
      const roots = items.filter(item => !item.parent_id).map(item => ({id:item.id,title:item.title,descendants:items.filter(c=>c.parent_id===item.id).length}));
      return ok({roots,lone_roots:roots.filter(r=>r.descendants===0).length,suggests:[]});
    }
    if (key === "GET /v1/organize/classify/plan") {
      return ok({
        mode:"preview",dry_run:false,ops:[],
        warnings:["Local structural repair preview only; no semantic classification, model request or changes were applied"],
        applied:0,
        summary:{total:items.length,pool_total:items.length,trivial_skipped:0,proposed:0,dry_run:true}
      });
    }
    if (key === "POST /v1/organize/classify") {
      if ([...url.searchParams.keys()].some(k => k !== "scenario")) problem(400,"invalid_request","Unexpected query parameter.");
      const allowed = ["limit","root","backend","all","causal","auto","space_id"];
      if (!body || typeof body !== "object" || Array.isArray(body) || Object.keys(body).some(k => !allowed.includes(k))) {
        problem(400,"invalid_request","Invalid organize classify request.");
      }
      if (body.limit !== undefined && (!Number.isInteger(body.limit) || body.limit < 1 || body.limit > 100000)) {
        problem(400,"invalid_parameter","Invalid limit.");
      }
      if (body.backend !== undefined && body.backend !== "ds" && body.backend !== "jev") {
        problem(400,"invalid_parameter","Invalid backend.");
      }
      for (const k of ["root","space_id"]) {
        if (body[k] !== undefined && typeof body[k] !== "string") problem(400,"invalid_parameter",`Invalid ${k}.`);
      }
      for (const k of ["all","causal","auto"]) {
        if (body[k] !== undefined && typeof body[k] !== "boolean") problem(400,"invalid_parameter",`Invalid ${k}.`);
      }
      if (typeof body.root === "string" && body.root.trim()) {
        const needle = body.root.trim().replace(/^#+/, "");
        const exact = items.find(m => m.id === needle);
        if (!exact) {
          const byTitle = items.filter(m => m.title === needle);
          if (byTitle.length !== 1) {
            const p8 = Array.from(needle).slice(0, 8).join("");
            const hits = items.filter(m => Array.from(m.id).slice(0, 8).join("") === p8);
            if (!hits.length) problem(404,"memory_not_found","Root memory not found.");
            if (hits.length > 1) problem(409,"ambiguous_prefix","Root prefix matches multiple memories.");
          }
        }
      }
      const mode = body.auto ? "auto" : body.causal ? "causal" : "standard";
      const backend = body.backend === "ds" ? "ds" : "typesafe";
      return ok({
        mode,
        applied: 0,
        summary: {total: items.length, matched: 0, mismatch: 0, unrooted: 0, low_confidence: 0},
        items: [],
        ops: [],
        warnings: [],
        backend,
        api_base: backend === "ds" ? "https://api.deepseek.com/v1" : "https://api.typesafe.ai/v1/systemone",
        model: backend === "ds" ? "deepseek-flash" : "jev-latest"
      });
    }
    if (key === "GET /v1/capabilities") {
      return ok({
        schema_version: 1,
        cli_version: "2.0.0-mock",
        capabilities: {
          memory_list_metadata: true,
          memory_metadata_flags: true,
          memory_metadata_gate_default: false,
          rerank: false,
          model: { install: false, install_rerank: false, profile_contract: 1, transport_contract: 1, methods: ["model.catalog","model.configure","model.switch","model.resume","model.progress","model.probe"], selection_scope: "library" }
        }
      });
    }
    if (key === "GET /v1/models/engine") {
      return ok({engine:engineState.engine,model:engineState.model,variants:[{name:"quantized"}],active_selection:null});
    }
    if (key === "PATCH /v1/models/engine") {
      if (!body || typeof body !== "object" || Array.isArray(body)) problem(400,"invalid_parameter","Invalid request body.");
      for (const k of Object.keys(body)) {
        if (!["engine","model","expected_revision"].includes(k)) problem(400,"invalid_parameter","Unknown field.");
      }
      for (const k of ["engine","model","expected_revision"]) {
        if (body[k] !== undefined && body[k] !== null && typeof body[k] !== "string") problem(400,"invalid_parameter","Invalid field type.");
      }
      const nextEngine = typeof body.engine === "string" ? body.engine.trim() : "";
      const nextModel = typeof body.model === "string" ? body.model.trim().toLowerCase() : "";
      const expectedRevision = typeof body.expected_revision === "string" ? body.expected_revision.trim() : "";
      if (!nextEngine && !nextModel) problem(400,"invalid_parameter","Specify engine or model.");
      if (nextEngine && !["cpu","gpu","npu"].includes(nextEngine)) problem(400,"invalid_parameter","Unknown engine.");
      if (nextModel && !["quantized","fp16","int8","uint8","q4","q4f16"].includes(nextModel)) problem(400,"invalid_parameter","Unknown model variant.");
      if (expectedRevision) {
        if (!/^[0-9a-f]{64}$/.test(expectedRevision)) problem(400,"invalid_parameter","engine revision must be a lowercase SHA-256 digest");
        if (expectedRevision !== engineState.revision) problem(409,"model_engine_conflict","Model engine configuration conflicts with active state.");
      }
      if (nextEngine) engineState.engine = nextEngine;
      if (nextModel) engineState.model = nextModel;
      engineState.revSeq += 1;
      engineState.revision = String(engineState.revSeq).padStart(64, "0");
      const out = {engine:engineState.engine,model:engineState.model,variants:[{name:"quantized"}],active_selection:null};
      if (nextEngine || expectedRevision) out.revision = engineState.revision;
      return ok(out);
    }
    if (key === "GET /v1/sessions/import/targets") {
      return ok({count:1,installed:1,targets:[{id:"codex",name:"Codex",installed:true,roots:["/mock/.codex/sessions"]}]});
    }
    if (key === "GET /v1/sessions/import/preview" || key === "POST /v1/sessions/import/apply") {
      const isApply = key.endsWith("/apply");
      const allowed = ["id","since","cwd","model","limit"];
      if (isApply) {
        if ([...url.searchParams.keys()].some(k => k !== "scenario")) problem(400,"invalid_request","Unexpected query parameter.");
        if (!body || typeof body !== "object" || Array.isArray(body) || Object.keys(body).some(k => !allowed.includes(k))) {
          problem(400,"invalid_request","Invalid session import request.");
        }
        for (const k of ["id","since","cwd","model"]) {
          if (body[k] !== undefined && typeof body[k] !== "string") problem(400,"invalid_parameter",`Invalid ${k} filter.`);
        }
        if (body.limit !== undefined && (!Number.isInteger(body.limit) || body.limit < 1 || body.limit > 2000)) {
          problem(400,"invalid_parameter","Invalid limit");
        }
      } else {
        for (const k of new Set(url.searchParams.keys())) {
          if (url.searchParams.getAll(k).length > 1) problem(400,"invalid_parameter","Duplicate query parameter.");
        }
        if ([...url.searchParams.keys()].some(k => k !== "scenario" && !allowed.includes(k))) {
          problem(400,"invalid_parameter","Unexpected query parameter.");
        }
        integer(url.searchParams.get("limit") ?? 200, 1, 2000, "limit");
      }
      const id = isApply ? body.id : url.searchParams.get("id");
      const since = isApply ? body.since : url.searchParams.get("since");
      const cwd = isApply ? body.cwd : url.searchParams.get("cwd");
      const model = isApply ? body.model : url.searchParams.get("model");
      if (id !== undefined && id !== null && id !== "" && id !== "codex") problem(400,"invalid_parameter","Unknown session platform.");
      let sinceMs = null;
      if (since !== undefined && since !== null) {
        const s = since.trim().toLowerCase();
        if (!s) problem(400,"invalid_parameter","Invalid since filter.");
        const now = new Date();
        const todayMidnight = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
        if (s === "today") sinceMs = todayMidnight;
        else if (s === "yesterday") sinceMs = todayMidnight - 86400000;
        else if (/^\d+d$/.test(s)) sinceMs = todayMidnight - Number(s.slice(0, -1)) * 86400000;
        else if (/^\d{4}(?:-\d{1,2}(?:-\d{1,2})?)?$/.test(s)) {
          const [y, m = 1, d = 1] = s.split("-").map(Number);
          const dt = Date.UTC(y, m - 1, d);
          const chk = new Date(dt);
          if (chk.getUTCFullYear() !== y || chk.getUTCMonth() !== m - 1 || chk.getUTCDate() !== d) problem(400,"invalid_parameter","Invalid since filter.");
          sinceMs = dt;
        } else {
          problem(400,"invalid_parameter","Invalid since filter.");
        }
      }
      const sessionMs = Date.parse(stamp);
      const matching = !cwd && !model && (sinceMs === null || sessionMs >= sinceMs)
        ? [{id:"codex-1",platform:"codex",title:"Mock Codex session"}] : [];
      const pending = matching.filter(s => !importedSessions.has(`${space}:${s.id}`));
      const skipped_imported = matching.length - pending.length;
      if (!isApply) {
        const by_platform = pending.length ? [{id:"codex",count:pending.length}] : [];
        return ok({scanned:matching.length,pending:pending.length,skipped_imported,deferred_by_limit:0,by_platform,sessions:pending});
      }
      for (const s of pending) {
        importedSessions.add(`${space}:${s.id}`);
        create({title:s.title,content:"Imported mock session",kind:"context",importance:"trivial"});
      }
      const by_platform = pending.length ? [{id:"codex",count:pending.length}] : [];
      return ok({imported:pending.length,scanned:matching.length,skipped_imported,deferred_by_limit:0,no_installed_stores:false,by_platform});
    }
    if (key === "GET /v1/reviews/due") {
      const at = url.searchParams.get("at") ?? stamp, project = url.searchParams.get("project");
      if (!/^\d{4}-\d\d-\d\dT/.test(at) || !Number.isFinite(Date.parse(at))) problem(400,"invalid_parameter","Invalid review time.");
      const due = items.filter(item=>(project === null || item.project === project) && item.valid_until && Date.parse(item.valid_until) <= Date.parse(at))
        .map(item=>({id:item.id,revision:reviews.get(item.id)?.[0]?.record_revision ?? "fixture-0",due_reasons:["expired"],reason_codes:["valid_until"]}));
      return ok({due,now:at,memory_revision:items.reduce((count,item)=>count+(reviews.get(item.id)?.length ?? 0),0),authority_errors:[]});
    }
    const rawResortCount = () => items.reduce((count,item)=>count+(reviews.get(item.id)?.length ?? 0),0);
    if (key === "GET /v1/organize/resort-status") return ok({count:Math.max(0, rawResortCount() - (resortResetBaseline.get(space) ?? 0)),threshold:100});
    if (key === "POST /v1/organize/resort/preview" || key === "POST /v1/organize/resort/apply") {
      if (!Array.isArray(body.ops) || !body.ops.length || body.ops.some(op => !op || typeof op.id !== "string" || typeof op.parent !== "string" || !op.id.trim() || !op.parent.trim()))
        problem(400,"invalid_parameter","Invalid resort ops.");
      const parentOf = new Map(items.filter(item => item.parent_id).map(item => [item.id, item.parent_id]));
      const resolved = body.ops.map(op => {
        const child = resolveByPrefix(op.id), parent = resolveByPrefix(op.parent);
        if (child.id === parent.id) problem(409,"tree_cycle","Cannot parent memory to itself.");
        let cursor = parent.id, steps = 0;
        while (cursor && steps++ <= items.length) {
          if (cursor === child.id) problem(409,"tree_cycle","Reparenting would create a cycle.");
          cursor = parentOf.get(cursor);
        }
        parentOf.set(child.id, parent.id);
        return {child, parent};
      });
      const apply = key.endsWith("/apply");
      if (apply) {
        for (const {child, parent} of resolved) child.parent_id = parent.id;
        if (resolved.length) resortResetBaseline.set(space, rawResortCount());
      }
      const out = resolved.map(({child, parent}) => ({id:child.id,short_id:shortId(child.id),parent_short_id:shortId(parent.id),title:child.title||""}));
      return ok(apply ? {moved:out.length,applied:true,counter:"reset",items:out} : {moved:out.length,applied:false,items:out});
    }
    if (key === "GET /v1/organize/audit") {
      const orphans = [], cycles = [], byTitle = new Map();
      for (const item of items) {
        if (item.parent_id && !items.some(parent=>parent.id === item.parent_id)) orphans.push(item.id);
        const ids = byTitle.get(item.title.trim()) ?? [];
        ids.push(item.id); byTitle.set(item.title.trim(),ids);
        const visited = new Set();
        let cursor = item;
        while (cursor) {
          if (visited.has(cursor.id)) { cycles.push(item.id); break; }
          visited.add(cursor.id);
          cursor = items.find(parent=>parent.id === cursor.parent_id);
        }
      }
      return ok({orphans,cycles,invalid_importance:items.filter(item=>item.importance && !["important","normal","trivial"].includes(item.importance)).map(item=>item.id),
        duplicate_titles:[...byTitle].filter(([title,ids])=>title && ids.length > 1).map(([title,ids])=>({title,ids}))});
    }
    if (key === "GET /v1/models/progress") {
      const op = [...ops.values()].find(op=>["model_download","model_switch"].includes(op.kind) && op.state === "running" && canAccessOperation(op));
      return ok(op ? {active:true,id:op.operation_id,phase:op.phase ?? op.kind,item:op.target.model_id,done:op.done ?? op.progress_percent,
        total:op.total ?? (op.phase ? null : 100),cancelled:false,cancellable:true,background:false} : {active:false});
    }
    if (["GET /v1/diary/search","GET /v1/diary/fragment"].includes(key)) {
      const max_chars = number("max_chars",4000,512,12000), search = path.endsWith("/search");
      let entries;
      if (search) {
        const query = url.searchParams.get("query");
        text(query,"query");
        if ([...query].length > 500 || !["hybrid","lexical"].includes(url.searchParams.get("mode") ?? "hybrid")) problem(400,"invalid_parameter","Invalid diary search.");
        entries = diary.filter(entry=>entry.content.toLowerCase().includes(query.toLowerCase())).slice(0,number("limit",5,1,20));
      } else {
        number("neighbors",1,0,1);
        const source = url.searchParams.get("source_id"), fragment = url.searchParams.get("fragment_id");
        text(source,"source_id"); text(fragment,"fragment_id");
        entries = diary.filter(entry=>entry.id === source && fragment === entry.id+":0");
        if (!entries.length) problem(404,"fragment_not_found","No diary fragment in this space.");
      }
      let remaining = max_chars;
      const fragments = entries.map(entry=>{
        const versionKey = space+"/"+entry.id, previous = journalVersions.get(versionKey);
        const version = previous?.content === entry.content ? previous.version : (previous?.version ?? 0)+1;
        journalVersions.set(versionKey,{content:entry.content,version});
        const scalars = [...entry.content], clipped = scalars.slice(0,remaining);
        remaining -= clipped.length;
        return {source_kind:"diary",evidence_state:"current",source_id:entry.id,fragment_id:entry.id+":0",source_version:"fixture-"+version,
          date:entry.date,title:entry.date,project:"",start:0,end:clipped.length,text:clipped.join(""),score:1,truncated:clipped.length < scalars.length};
      });
      return ok({items:fragments,semantic_ready:false,pending_fragments:0,truncated:fragments.some(fragment=>fragment.truncated),max_chars,offset_unit:"unicode_scalar"});
    }
    if (key === "POST /v1/query-log/mark") {
      if (Object.keys(body).some(field=>!["request_id","ids","good","source","space_id"].includes(field)) ||
          typeof body.request_id !== "string" || !/^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(body.request_id) ||
          typeof body.good !== "boolean" || !["human","model","task_outcome"].includes(body.source) || !Array.isArray(body.ids) || !body.ids.length)
        problem(400,"invalid_feedback","Supply a query request and candidate verdicts.");
      const detail = queryDetails.get(body.request_id);
      if (!detail || detail.space !== space || body.ids.some(id=>!detail.ids.includes(id))) problem(400,"invalid_feedback","Mark only candidates of this query in this space.");
      let revision = 0;
      for (const id of new Set(body.ids)) {
        const old = detail.feedback.get(id);
        const next = old?.good === body.good && old?.source === body.source ? old.revision : ++feedbackRevision;
        detail.feedback.set(id,{good:body.good,source:body.source,revision:next});
        revision = Math.max(revision,next);
      }
      const entry = queries.get(space).find(entry=>entry.id === detail.entryId);
      entry.good_count = [...detail.feedback.values()].filter(mark=>mark.good).length;
      entry.bad_count = detail.feedback.size-entry.good_count;
      return ok({request_id:body.request_id,revision});
    }
    if (key === "POST /v1/grants") {
      const proof = headers["x-respire-handshake-proof"];
      const challengeExpires = challenges.get(proof);
      if (!challengeExpires || challengeExpires <= currentTime() || !account)
        problem(401,"owner_proof_rejected","Synthetic owner proof rejected.");
      if ([...url.searchParams.keys()].some(k => k !== "scenario")) problem(400,"invalid_request","Unexpected query parameter.");
      if (Object.keys(body).some(k => k !== "root_id" && k !== "label")) problem(400,"invalid_request","Unknown grant field.");
      if (typeof body.root_id !== "string" || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(body.root_id)) problem(400,"invalid_request","Use a full grant root UUID.");
      if (typeof body.label !== "string" || !body.label.trim() || new TextEncoder().encode(body.label).length > 128) problem(400,"invalid_request","Enter a valid grant label.");
      const root = body.root_id.toLowerCase();
      if (!items.some(m => m.id === root)) problem(404,"memory_not_found","Memory not found.");
      challenges.delete(proof);
      const grant = {id:"00000000-0000-4000-8000-" + String(100 + grants.length).padStart(12, "0"), label:body.label, root_id:root, created_at:stamp, revoked:false};
      grants.push(grant);
      return ok({grant, token:"synthetic-grant-token-" + grants.length}, 201);
    }
    if (key === "POST /v1/models/active/probe") {
      if ([...url.searchParams.keys()].some(k => k !== "scenario")) problem(400,"invalid_request","Unexpected query parameter.");
      if (Array.isArray(body) || Object.keys(body).some(k => k !== "text")) problem(400,"invalid_request","Invalid active model probe request.");
      if ("text" in body && typeof body.text !== "string") problem(400,"invalid_request","Probe text must be a string.");
      const eng = activeEngine?.() ?? "cpu";
      const mod = activeModel?.();
      return ok({selected:eng.toUpperCase(), backend:eng==="mlx"?"mlx":"onnx", fallbacks:[], fallbacks_scope:"engine_selection", cpu_node_fallback:eng==="cpu"?"not_applicable":"allowed", node_assignment:"not_measured", ready:true, dimensions:mod?.dimensions ?? 1024, elapsed_ms:4, cosine:1, reference:"CPU", model:mod?.id ?? active?.() ?? "m3"});
    }
    if (key === "POST /v1/index/rebuild") {
      if ([...url.searchParams.keys()].some(k => k !== "scenario")) problem(400,"invalid_request","Unexpected query parameter.");
      if (Array.isArray(body) || !body || typeof body !== "object" || Object.keys(body).length > 0) problem(400,"invalid_request","Invalid index rebuild request.");
      if ([...ops.values()].some(o => (o.kind === "model_switch" || o.kind === "model_download" || o.kind === "index_rebuild") && o.state === "running" && canAccessOperation(o))) {
        problem(409,"operation_in_progress","Another model operation is running.");
      }
      const mod = activeModel?.();
      const scopeKey = `${space}:${mod?.id ?? "m3"}`;
      let seen = indexedRevisions.get(scopeKey);
      if (!seen) {
        seen = new Map();
        indexedRevisions.set(scopeKey, seen);
      }
      const sig = item => JSON.stringify([reviews.get(item.id)?.[0]?.record_revision ?? null, item]);
      const reembedded = items.filter(item => seen.get(item.id) !== sig(item)).length;
      const snapshot = items.map(item => [item.id, sig(item)]);
      return ok(startOperation("index_rebuild",{
        reembedded,
        dims:mod?.dimensions ?? 768,
        commit:() => {
          seen.clear();
          for (const [id, rev] of snapshot) seen.set(id, rev);
        },
      }),202);
    }
    if (key === "POST /v1/memories/share/preview" || key === "POST /v1/memories/share/import") {
      const isImport = key.endsWith("/import");
      const allowed = isImport ? ["payload","parent","title","force","space_id"] : ["payload","title","space_id"];
      if (!body || typeof body !== "object" || Array.isArray(body) || Object.keys(body).some(k => !allowed.includes(k))) {
        problem(400,"invalid_request","Invalid share import request.");
      }
      if (typeof body.payload !== "string" || !body.payload.trim()) problem(400,"invalid_request","Supply a share payload.");
      if (isImport && body.force !== undefined && typeof body.force !== "boolean") problem(400,"invalid_request","Invalid force flag.");
      for (const k of ["parent","title","space_id"]) {
        if (body[k] !== undefined && typeof body[k] !== "string") problem(400,"invalid_request",`Invalid ${k}.`);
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
        if (!shareMatch) problem(400,"invalid_request","Invalid share payload.");
        try {
          parsed = JSON.parse(gunzipSync(Buffer.from(shareMatch[1].replace(/\s+/g, ""), "base64")).toString("utf8"));
        } catch { problem(400,"invalid_request","Invalid share payload."); }
      }
      if (!parsed || parsed.v !== 1 || typeof parsed.kind !== "string" || !Array.isArray(parsed.items) || parsed.items.length === 0) problem(400,"invalid_request","Invalid share payload.");
      for (const k of ["root_title","created_at","device","source_user"]) {
        if (parsed[k] !== undefined && typeof parsed[k] !== "string") problem(400,"invalid_request",`Invalid share payload ${k}.`);
      }
      for (const it of parsed.items) {
        if (!it || typeof it !== "object" || Array.isArray(it)) problem(400,"invalid_request","Invalid share item.");
        if (typeof it.id !== "string" || !it.id || typeof it.content !== "string") problem(400,"invalid_request","Invalid share item fields.");
        for (const k of ["title","kind","parent_id","importance","created_at","updated_at","supersedes","superseded_by"]) {
          if (it[k] !== undefined && typeof it[k] !== "string") problem(400,"invalid_request",`Invalid share item ${k}.`);
        }
        for (const k of ["tags","see_also"]) {
          if (it[k] !== undefined && (!Array.isArray(it[k]) || it[k].some(v => typeof v !== "string"))) problem(400,"invalid_request",`Invalid share item ${k}.`);
        }
      }
      const rootTitle = (typeof body.title === "string" && body.title.trim()) ? body.title.trim() : String(parsed.root_title || "Imported");
      if (!isImport) {
        const chars = parsed.items.reduce((n, it) => n + [...String(it.content || "")].length, 0);
        const candidates = items.filter(m => m.title && rootTitle && m.title.toLowerCase().includes(rootTitle.toLowerCase())).slice(0, 5)
          .map(m => ({id:m.id,short_id:m.id.slice(0,8),title:m.title,score:0.85,suggest:"same-topic/merge"}));
        return ok({root_title:rootTitle,count:parsed.items.length,chars,from:String(parsed.device||"mock"),candidates,hint:"share-import"});
      }
      let parent = "";
      if (typeof body.parent === "string" && body.parent.trim()) {
        const needle = body.parent.trim();
        const exact = items.find(m => m.id === needle);
        const hits = exact ? [exact] : items.filter(m => m.id.startsWith(needle));
        if (!hits.length) problem(404,"memory_not_found","Parent memory not found.");
        if (hits.length > 1) problem(409,"ambiguous_prefix","Parent prefix matches multiple memories.");
        parent = hits[0].id;
      }
      if (!body.force && !parent && parsed.items.some(it => items.some(m => m.title && m.title === it.title))) {
        problem(409,"share_import_conflict","Same-topic memory exists.");
      }
      const active = parsed.items.filter(it => String(it.content || "").trim());
      const oldIndex = new Map();
      const validKinds = new Set(["context","decision","preference","task","emotion","time","skill","knowledge","hypothesis","reflection","self"]);
      for (const it of active) {
        if (typeof it.id !== "string" || !it.id) problem(400,"invalid_request","Invalid share payload item id.");
        if (oldIndex.has(it.id)) problem(400,"invalid_request","Duplicate id in share payload.");
        if (!validKinds.has((it.kind ?? "").trim().toLowerCase())) problem(400,"invalid_request","Unknown imported memory kind.");
        if ((Array.isArray(it.see_also) && it.see_also.includes(it.id)) || it.supersedes === it.id || it.superseded_by === it.id || (it.supersedes && it.supersedes === it.superseded_by)) {
          problem(400,"invalid_request","Invalid share memory relation.");
        }
        oldIndex.set(it.id, it);
      }
      for (const it of active) {
        const chain = new Set();
        let cur = it;
        while (cur) {
          if (chain.has(cur.id)) problem(400,"invalid_request","Share payload parent chain contains a cycle.");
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
          const created = create({title:String(it.title||rootTitle),content:String(it.content),kind:it.kind.trim().toLowerCase(),importance:String(it.importance||"trivial"),parent_id:attachId});
          createdByOld.set(it.id, created.data.id);
        }
      }
      return ok({root_title:rootTitle,imported:active.length,skipped:parsed.items.length-active.length,reattached,orphaned,parent});
    }
  };
}
