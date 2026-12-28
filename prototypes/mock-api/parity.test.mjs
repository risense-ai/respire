import assert from "node:assert/strict";
import test from "node:test";
import {methods,schemas,validate} from "./contract-check.mjs";
import {harness,local,proofHeaders} from "./http-harness.mjs";

const scopes = ["grants:read","grants:revoke","stats:read","query-log:read","reviews:read","sync-conflicts:read"];
const grant = "00000000-0000-4000-8000-000000000001";
const cases = [
  ["GET /v1/health",200], ["GET /v1/status/light",200], ["GET /v1/memories",200],
  ["POST /v1/memories",201,{content:"Synthetic note",title:"Test",tags:["fixture"]}],
  ["GET /v1/memories/{memoryId}",200], ["PATCH /v1/memories/{memoryId}",200,{content:"Updated note",tags:[]}],
  ["DELETE /v1/memories/{memoryId}",204], ["POST /v1/memories/recall",200,{query:"research"}],
  ["GET /v1/diary",200], ["POST /v1/diary",200,{date:"2026-11-23",content:"Synthetic journal"}],
  ["POST /v1/organize/deepen/plan",200,{}], ["POST /v1/organize/deepen/apply",202,{plan_id:"plan-studio"}],
  ["POST /v1/organize/split",202,{memory_id:"note-1"}], ["GET /v1/organize/suggestions",200],
  ["GET /v1/models/catalog",200], ["GET /v1/models/active-assets",200],
  ["POST /v1/models/switch",202,{model_id:"m3"}], ["POST /v1/models/downloads",202,{model_id:"m3"}],
  ["POST /v1/models/probe",200,{model_id:"granite-311m-r2",variant:"quint8_avx2",engine:"cpu"}],
  ["POST /v1/models/active/probe",200,{text:"benchmark 0"}],
  ["POST /v1/index/rebuild",202],
  ["POST /v1/models/delete",200,{model_id:"m3",variant:"quantized"}],
  ["GET /v1/operations/{operationId}",200], ["DELETE /v1/operations/{operationId}",202],
  ["GET /v1/operations/{operationId}/events",200], ["GET /v1/spaces",200], ["POST /v1/spaces",201,{name:"New space"}],
  ["GET /v1/spaces/{spaceId}",200], ["PATCH /v1/spaces/{spaceId}",200,{name:"Renamed archive"}],
  ["DELETE /v1/spaces/{spaceId}",204], ["GET /v1/spaces/{spaceId}/members",200],
  ["POST /v1/spaces/{spaceId}/members",201,{identifier:"Fixture editor",role:"editor"}],
  ["GET /v1/sync/status",200], ["POST /v1/sync/trigger",202], ["GET /v1/host/account",200],
  ["POST /v1/host/transactions/login",200,{mode:"offline_keygen"}], ["POST /v1/host/transactions/logout",200],
  ["GET /v1/host/config",200], ["PATCH /v1/host/config",200,{language:"en",proxy_url:null}],
  ["GET /v1/backups/export",200], ["POST /v1/backups/import",202], ["GET /v1/grants",200],
  ["POST /v1/grants",201,{root_id:"00000000-0000-4000-8000-000000000002",label:"Fixture grant"}],
  ["DELETE /v1/grants/{grantId}",204], ["GET /v1/stats",200], ["GET /v1/query-log",200],
  ["GET /v1/memories/{memoryId}/reviews",200], ["GET /v1/sync/conflicts",200],
  ["POST /v1/auth/handshake",200,{scopes}],
  ["GET /v1/memories/resolve",200,undefined,"prefix=note-999"],
  ["GET /v1/memories/receipts/{operationId}",200],
  ["POST /v1/memories/candidates",200,{content:"field notes"}],
  ["POST /v1/memories/merge",201,{ids:["note-1","note-3"],content:"Merged field notes"}],
  ["GET /v1/memories/{memoryId}/chain",200],
  ["POST /v1/memories/{memoryId}/retitle",200,{title:"Retitled field notes"}],
  ["POST /v1/memories/{memoryId}/restore",200],
  ["POST /v1/memories/{memoryId}/purge",200],
  ["POST /v1/memories/{memoryId}/promote",200],
  ["GET /v1/tree",200], ["GET /v1/taxonomy",200], ["GET /v1/prompt",200], ["GET /v1/agent-config",200],
  ["GET /v1/reviews/due",200], ["GET /v1/organize/resort-status",200], ["GET /v1/organize/audit",200],
  ["GET /v1/models/progress",200], ["GET /v1/models/engine",200], ["PATCH /v1/models/engine",200,{engine:"gpu"}], ["GET /v1/diary/search",200,undefined,"query=field&mode=lexical"],
  ["GET /v1/diary/fragment",200,undefined,"source_id=day-1&fragment_id=day-1%3A0"],
  ["POST /v1/query-log/mark",200,{request_id:"00000000-0000-4000-8000-000000000001",ids:["note-1"],good:true,source:"human"}],
  ["GET /v1/memory-revision",200], ["GET /v1/capabilities",200], ["GET /v1/doctor",200],
  ["GET /v1/materials/book",200,undefined,"root=note-1"], ["GET /v1/materials/portrait",200],
  ["GET /v1/materials/tree",200,undefined,"root=note-1"],
  ["GET /v1/memories/share",200,undefined,"root=note-1"],
  ["POST /v1/memories/share/preview",200,{payload:JSON.stringify({v:1,kind:"subtree",root_title:"Preview",items:[{id:"s1",title:"Preview",content:"hello"}]})}],
  ["POST /v1/memories/share/import",200,{payload:JSON.stringify({v:1,kind:"subtree",root_title:"Import",items:[{id:"s1",title:"Import Unique",content:"hello",kind:"context"}]}),force:true}],
  ["GET /v1/memories/export",200],
  ["GET /v1/organize/duplicates",200], ["GET /v1/organize/tree-cure",200],
  ["GET /v1/organize/classify/plan",200],
  ["POST /v1/organize/classify",200,{}],
  ["GET /v1/sessions/import/preview",200], ["GET /v1/sessions/import/targets",200],
  ["POST /v1/sessions/import/apply",200,{}],
  ["POST /v1/organize/resort/preview",200,{ops:[{id:"note-3",parent:"note-1"}]}],
  ["POST /v1/organize/resort/apply",200,{ops:[{id:"note-3",parent:"note-1"}]}],
  ["POST /v1/library/create",409,{instance_id:"preview",generation:0,data_dir:"fixture://multi-account/library"}],
  ["POST /v1/library/migrate",409,{instance_id:"preview",generation:0,data_dir:"fixture://multi-account/library"}]
];
async function issueProof(h,scenario = "multi-account") {
  const response = await h.call("POST","/preview/owner-challenge?scenario="+scenario,{});
  assert.equal(response.status,200,response.text);
  assert.equal(response.headers["cache-control"],"no-store");
  return {"content-type":"application/json",...proofHeaders(response.json().challenge)};
}
function check(key,response) {
  const operation = methods.get(key);
  const mapping = operation.responses[response.status] ?? operation.responses.default;
  assert.ok(mapping,"Unmapped status " + response.status);
  assert.equal(response.headers["content-type"],mapping.media,key);
  if (!mapping.media) { assert.equal(response.bytes.length,0); return; }
  if (mapping.media === "application/octet-stream") { assert.ok(response.bytes.length > 0); return; }
  if (mapping.media === "text/event-stream") {
    for (const frame of response.text.trim().split("\n\n")) {
      const [event,data] = frame.split("\n");
      assert.match(event,/^event: /); assert.match(data,/^data: /);
      const typed = {event:event.slice(7),data:JSON.parse(data.slice(6))};
      validate(typed,mapping.schema);
      assert.equal(typed.event,typed.data.state === "running" ? "progress" : typed.data.state);
    }
  } else {
    const data = response.json();
    validate(data,mapping.schema);
    if (response.status >= 400) assert.equal(data.status,response.status);
  }
}
test("canonical parity is exactly 92 methods with no missing or extra templates",()=>{
  assert.equal(methods.size,92);
  assert.equal(cases.length,92);
  assert.deepEqual(cases.map(c=>c[0]).sort(),[...methods.keys()].sort());
  assert.throws(()=>validate({items:[{id:"bad"}]},schemas.AccessGrantListResponse));
  assert.throws(()=>validate({event:"unknown",data:{}},schemas.OperationEvent));
  for (const key of ["GET /v1/memories/resolve","GET /v1/tree","GET /v1/taxonomy"])
    assert.throws(()=>validate({},methods.get(key).responses[200].schema));
  assert.throws(()=>validate({nodes:[{id:"bad"}]},methods.get("GET /v1/tree").responses[200].schema));
});
for (const [key,expected,input,query] of cases) test(key + " maps success and RFC Problem responses",async()=>{
  const h = harness(key.endsWith("/events") ? 2 : 60000);
  try {
    const [method,template] = key.split(" ");
    const path = template.replace("{memoryId}","note-1").replace("{spaceId}","archive").replace("{operationId}","op-1").replace("{grantId}",grant);
    const url = path + "?scenario=multi-account" + (query ? "&"+query : "");
    let body = input, headers = local;
    if (template === "/v1/organize/deepen/apply") assert.equal((await h.call("POST","/v1/organize/deepen/plan?scenario=multi-account",{})).status,200);
    if (template === "/v1/models/switch") assert.equal((await h.call("POST","/v1/models/probe?scenario=multi-account",{model_id:"m3",engine:"cpu"})).status,200);
    if (template.startsWith("/v1/memories/receipts/"))
      assert.equal((await h.call("POST","/v1/memories?scenario=multi-account",{content:"Committed receipt source",operation_id:"op-1"})).status,201);
    else if (template.includes("{operationId}") || template === "/v1/models/progress")
      assert.equal((await h.call("POST","/v1/models/downloads?scenario=multi-account",{model_id:"m3"})).status,202);
    if (template === "/v1/query-log/mark") assert.equal((await h.call("POST","/v1/memories/recall?scenario=multi-account",{query:"research"})).status,200);
    if (template === "/v1/backups/import") {
      body = (await h.call("GET","/v1/backups/export?scenario=multi-account")).bytes;
      headers = {...local,"content-type":"application/octet-stream"};
    }
    if (methods.get(key).scope) {
      const owner = await h.call("POST","/v1/auth/handshake?scenario=multi-account",{scopes},await issueProof(h));
      assert.equal(owner.status,200);
      headers = {...local,authorization:"Bearer " + owner.json().access_token};
    }
    if (template === "/v1/auth/handshake" || key === "POST /v1/grants") headers = await issueProof(h);
    if (methods.get(key).requestSchema && body !== undefined) validate(body,methods.get(key).requestSchema);
    const response = await h.call(method,url,body,headers);
    assert.equal(response.status,expected,response.text);
    check(key,response);
    if (template === "/v1/auth/handshake") assert.equal(response.headers["cache-control"],"no-store");
    const denied = await h.call(method,key === "GET /v1/health" ? path+"?scenario=unknown" : url,body,{"content-type":headers["content-type"]});
    assert.equal(denied.status,key === "GET /v1/health" ? 400 : 401,denied.text);
    check(key,denied);
    if (denied.status === 401) assert.equal(denied.headers["www-authenticate"],"Bearer");
  } finally { h.close(); }
});
test("typed SSE covers completed, rollback failure, cancellation, and terminal replay",async()=>{
  for (const [scenario,cancel,terminal] of [["rich-1k",false,"completed"],["switch-rollback-error",false,"failed"],["rich-1k",true,"cancelled"]]) {
    const h = harness();
    try {
      const op = (await (async()=>{
        assert.equal((await h.call("POST","/v1/models/probe?scenario="+scenario,{model_id:"m3",engine:"cpu"})).status,200);
        return h.call("POST","/v1/models/switch?scenario="+scenario,{model_id:"m3"});
      })()).json();
      const base = "/v1/operations/"+op.operation_id;
      if (cancel) await h.call("DELETE",base+"?scenario="+scenario);
      const response = await h.call("GET",base+"/events?scenario="+scenario);
      check("GET /v1/operations/{operationId}/events",response);
      const frames = response.text.trim().split("\n\n");
      const final = JSON.parse(frames.at(-1).split("\ndata: ")[1]);
      assert.equal(final.state,terminal);
      assert.deepEqual(final,(await h.call("GET",base+"?scenario="+scenario)).json());
      const replay = await h.call("GET",base+"/events?scenario="+scenario);
      assert.equal(replay.text,frames.at(-1)+"\n\n");
      if (terminal === "failed") assert.equal((await h.call("GET","/v1/models/catalog?scenario="+scenario)).json().active_model_id,"granite-311m-r2");
    } finally { h.close(); }
  }
});
test("in-flight download conflict and completed pinned weight deletion match the contract",async()=>{
  const h = harness();
  const key = "POST /v1/models/delete";
  const target = {model_id:"m3",variant:"quantized"};
  try {
    const start = await h.call("POST","/v1/models/downloads",{...target,mirror:"https://hf-mirror.net"});
    assert.equal(start.status,202);
    const blocked = await h.call("POST","/v1/models/delete",target);
    assert.equal(blocked.status,409);
    check(key,blocked);
    assert.equal(blocked.json().code,"operation_in_progress");
    const events = await h.call("GET",`/v1/operations/${start.json().operation_id}/events`);
    check("GET /v1/operations/{operationId}/events",events);
    assert.match(events.text,/event: completed/);
    const removed = await h.call("POST","/v1/models/delete",target);
    assert.equal(removed.status,200);
    check(key,removed);
    assert.deepEqual(removed.json(),{...target,freed_bytes:569694530,deleted_paths:["fixture/m3/onnx/model_quantized.onnx"]});
  } finally { h.close(); }
});
test("media, JSON, missing resources and invalid input use contract ProblemDetails",async()=>{
  const h = harness();
  try {
    for (const [key,url,body,status,headers] of [
      ["POST /v1/backups/import","/v1/backups/import",{},415,local],
      ["POST /v1/backups/import","/v1/backups/import",Buffer.from("not an archive"),400,{...local,"content-type":"application/octet-stream"}],
      ["POST /v1/memories","/v1/memories",Buffer.from("{"),400,local],
      ["POST /v1/memories","/v1/memories",[],400,local],
      ["POST /v1/memories","/v1/memories",{},400,local],
      ["GET /v1/memories","/v1/memories?limit=201",undefined,400,local],
      ["GET /v1/memories/{memoryId}","/v1/memories/missing",undefined,404,local],
      ["GET /v1/spaces/{spaceId}/members","/v1/spaces/missing/members",undefined,404,local],
      ["GET /v1/operations/{operationId}/events","/v1/operations/missing/events",undefined,404,local],
      ["POST /v1/models/downloads","/v1/models/downloads",{model_id:"unknown"},400,local],
      ["PATCH /v1/host/config","/v1/host/config",{model_mirror:"not-a-mirror"},400,local],
      ["POST /v1/models/probe","/v1/models/probe",{model_id:"granite-311m-r2",variant:"missing"},400,local],
      ["POST /v1/models/probe","/v1/models/probe",{model_id:"granite-97m-r2"},400,local],
      ["POST /v1/models/switch","/v1/models/switch",{model_id:"m3",variant:"quantized"},409,local],
      ["POST /v1/models/delete","/v1/models/delete",{model_id:"granite-311m-r2",variant:"quint8_avx2"},409,local],
      ["POST /v1/models/delete","/v1/models/delete",{model_id:"bge-base-zh-v1.5"},400,local],
      ["GET /v1/memories/resolve","/v1/memories/resolve?prefix=note-1",undefined,409,local],
      ["GET /v1/memories/resolve","/v1/memories/resolve",undefined,400,local],
      ["GET /v1/memories/receipts/{operationId}","/v1/memories/receipts/missing",undefined,404,local],
      ["POST /v1/memories/candidates","/v1/memories/candidates",{content:""},400,local],
      ["POST /v1/memories/merge","/v1/memories/merge",{ids:["note-1","missing"],content:"Merged"},404,local],
      ["GET /v1/memories/{memoryId}/chain","/v1/memories/note-1/chain?depth=0",undefined,400,local],
      ["POST /v1/memories/{memoryId}/retitle","/v1/memories/note-1/retitle",{title:""},400,local],
      ["GET /v1/tree","/v1/tree?from=missing",undefined,404,local],
      ["GET /v1/taxonomy","/v1/taxonomy?space_id=missing",undefined,404,local],
      ["GET /v1/prompt","/v1/prompt?space_id=missing",undefined,404,local],
      ["GET /v1/agent-config","/v1/agent-config?space_id=missing",undefined,404,local],
      ["GET /v1/reviews/due","/v1/reviews/due?at=invalid",undefined,400,local],
      ["GET /v1/organize/resort-status","/v1/organize/resort-status?space_id=missing",undefined,404,local],
      ["GET /v1/organize/audit","/v1/organize/audit?space_id=missing",undefined,404,local],
      ["GET /v1/models/progress","/v1/models/progress?space_id=missing",undefined,404,local],
      ["GET /v1/diary/search","/v1/diary/search?query=field&max_chars=511",undefined,400,local],
      ["GET /v1/diary/fragment","/v1/diary/fragment?source_id=day-1&fragment_id=missing",undefined,404,local],
      ["POST /v1/query-log/mark","/v1/query-log/mark",{request_id:"00000000-0000-4000-8000-000000000001",ids:["note-1"],good:true,source:"human"},400,local]
    ]) {
      const response = await h.call(key.split(" ")[0],url,body,headers);
      assert.equal(response.status,status,response.text); check(key,response);
    }
  } finally { h.close(); }
});
test("Recall and Diary enforce JSON types and Gregorian dates",async()=>{
  const h = harness();
  const recall = "/v1/memories/recall", diary = "/v1/diary";
  const search = {query:"field"}, entry = {content:"Leap day"};
  async function reject(method,url,body,code) {
    const response = await h.call(method,url,body);
    assert.equal(response.status,400,response.text);
    check(method+" "+url.split("?")[0],response);
    assert.equal(response.json().code,code);
  }
  try {
    for (const top_k of ["4",[4],null,true,4.5,0,101])
      await reject("POST",recall,{...search,top_k},"invalid_parameter");
    await reject("POST",recall,{query:2},"invalid_query");
    await reject("POST",recall,{...search,space_id:["studio"]},"invalid_parameter");
    for (const date of ["2026-02-29","1900-02-29","2026-04-31","2026-13-01","2026-01-00","2026-2-03",""]) {
      await reject("GET",diary+"?date="+date,undefined,"invalid_parameter");
      await reject("POST",diary,{...entry,date},"invalid_entry");
    }
    for (const date of [["2024-02-29"],null,20240229])
      await reject("POST",diary,{...entry,date},"invalid_entry");
    await reject("POST",diary,{date:"2024-02-29",content:42},"invalid_entry");
    assert.equal((await h.call("GET",diary)).json().entries.length,1);
    for (const [body,expected] of [[search,10],[{...search,top_k:4},4]]) {
      const found = await h.call("POST",recall,body);
      assert.equal(found.status,200,found.text);
      check("POST "+recall,found);
      assert.equal(found.json().hits.length,expected);
    }
    for (const date of ["0001-01-01","2000-02-29","2024-02-29"]) {
      const saved = await h.call("POST",diary,{...entry,date});
      assert.equal(saved.status,200,saved.text);
      check("POST "+diary,saved);
      const loaded = await h.call("GET",diary+"?date="+date);
      check("GET "+diary,loaded);
      assert.deepEqual(loaded.json().entries,[saved.json()]);
    }
  } finally { h.close(); }
});
test("preview challenges and leases stay within their scenario",async()=>{
  const h = harness();
  try {
    const issue = "/preview/owner-challenge", exchange = "/v1/auth/handshake", stats = "/v1/stats";
    assert.equal((await h.call("POST",issue,{},{"content-type":"application/json"})).status,401);
    assert.equal((await h.call("POST",issue+"?scenario=empty",{})).status,401);
    const multi = await issueProof(h), rich = await issueProof(h,"rich-1k");
    const wrong = await h.call("POST",exchange,{scopes},multi);
    assert.equal(wrong.status,401);
    check("POST "+exchange,wrong);
    const owner = await h.call("POST",exchange+"?scenario=multi-account",{scopes},multi);
    assert.equal(owner.status,200);
    assert.equal((await h.call("POST",exchange,{scopes},rich)).status,200);
    const auth = {authorization:"Bearer "+owner.json().access_token};
    assert.equal((await h.call("GET",stats,undefined,auth)).status,401);
    assert.equal((await h.call("GET",stats+"?scenario=multi-account",undefined,auth)).status,200);
  } finally { h.close(); }
});
test("organize analysis min query matches Runtime binary64 inclusive [0, 1] bounds",async()=>{
  const h = harness();
  try {
    for (const path of ["/v1/organize/duplicates","/v1/organize/tree-cure"]) {
      for (const okMin of ["0","1","-0"]) {
        const res = await h.call("GET",`${path}?scenario=multi-account&min=${okMin}`);
        assert.equal(res.status,200,`${path} min=${okMin}`);
      }
      for (const badMin of ["","%20","0x0","%200%20","-0.1","1.00000001","-1e-50","1.0000000596046447753906251","1.1","NaN","Infinity"]) {
        const res = await h.call("GET",`${path}?scenario=multi-account&min=${badMin}`);
        assert.equal(res.status,400,`${path} min=${badMin}`);
      }
    }
  } finally { h.close(); }
});
test("organize resort rejects cyclic multi-operation plans in preview and apply",async()=>{
  const h = harness();
  try {
    const cyclic = {ops:[{id:"note-3",parent:"note-1"},{id:"note-1",parent:"note-3"}]};
    for (const path of ["/v1/organize/resort/preview","/v1/organize/resort/apply"]) {
      const res = await h.call("POST",`${path}?scenario=multi-account`,cyclic);
      assert.equal(res.status,409,`${path} cyclic`);
      assert.equal(res.json().code,"tree_cycle");
    }
    const created = await h.call("POST","/v1/memories?scenario=multi-account",{title:"Unique Resort Target",content:"body"});
    assert.equal(created.status,201);
    const applied = await h.call("POST","/v1/organize/resort/apply?scenario=multi-account",{ops:[{id:"Unique Resort Target",parent:"note-1"}]});
    assert.equal(applied.status,200);
    const status = await h.call("GET","/v1/organize/resort-status?scenario=multi-account");
    assert.equal(status.status,200);
    assert.equal(status.json().count,0);
    const shortMiss = await h.call("POST","/v1/organize/resort/preview?scenario=multi-account",{ops:[{id:"note",parent:"note-1"}]});
    assert.equal(shortMiss.status,404);
  } finally { h.close(); }
});
test("memory share advertises capability and exports multi-level subtrees with Unicode scalar counts",async()=>{
  const h = harness();
  try {
    const health = await h.call("GET","/v1/health?scenario=multi-account");
    assert.equal(health.status,200);
    assert.ok(health.json().capabilities.includes("memories.v1.share"));
    const root = await h.call("POST","/v1/memories?scenario=multi-account",{title:"Share L1",content:"😀"});
    const child = await h.call("POST","/v1/memories?scenario=multi-account",{title:"Share L2",content:"ab",parent_id:root.json().id});
    const grand = await h.call("POST","/v1/memories?scenario=multi-account",{title:"Share L3",content:"\u4e2d",parent_id:child.json().id});
    assert.equal(grand.status,201);
    const shared = await h.call("GET",`/v1/memories/share?scenario=multi-account&root=${root.json().id}`);
    assert.equal(shared.status,200);
    assert.equal(shared.json().count,3);
    assert.equal(shared.json().chars,4);
    assert.equal(JSON.parse(shared.json().payload).items.length,3);
    assert.equal((await h.call("GET","/v1/memories/share?scenario=multi-account&root=not")).status,404);
    await h.call("POST","/v1/memories?scenario=multi-account",{title:"note",content:"unique title"});
    const byTitle = await h.call("GET","/v1/memories/share?scenario=multi-account&root=note");
    assert.equal(byTitle.status,200);
    assert.equal(byTitle.json().root,"note");
    assert.ok(health.json().capabilities.includes("organize.v1.plan"));
    assert.ok(health.json().capabilities.includes("models.v1.engine"));
    assert.ok(health.json().capabilities.includes("sessions.v1.import_preview"));
    assert.ok(health.json().capabilities.includes("sessions.v1.import_targets"));
    for (const bad of ["?limit=0", "?limit=2001"]) {
      assert.equal((await h.call("GET",`/v1/sessions/import/preview${bad}`)).status,400);
    }
    assert.ok(health.json().capabilities.includes("memories.v1.export"));
    const exportedAll = await h.call("GET","/v1/memories/export?scenario=multi-account");
    assert.equal(exportedAll.status,200);
    assert.equal(exportedAll.json().exported,exportedAll.json().items.length);
    assert.ok(exportedAll.json().items.some(item=>item.id === root.json().id));
    const exportedArchive = await h.call("GET","/v1/memories/export?scenario=multi-account&space_id=archive");
    assert.equal(exportedArchive.status,200);
    assert.equal(exportedArchive.json().exported,exportedArchive.json().items.length);
    assert.ok(exportedArchive.json().items.every(item=>item.space_id === "archive"));
    assert.equal((await h.call("PATCH","/v1/models/engine",{engine:"gpu",extra:1})).status,400);
    assert.equal((await h.call("PATCH","/v1/models/engine",{engine:123})).status,400);
    assert.equal((await h.call("PATCH","/v1/models/engine",{engine:"CPU"})).status,400);
    const modelOnly = await h.call("PATCH","/v1/models/engine",{model:" FP16 "});
    assert.equal(modelOnly.status,200);
    assert.equal(modelOnly.json().model,"fp16");
    assert.equal(modelOnly.json().revision,undefined);
    assert.equal((await h.call("PATCH","/v1/models/engine",{model:"int8",expected_revision:"0"})).status,400);
    assert.equal((await h.call("PATCH","/v1/models/engine",{model:"int8",expected_revision:"f".repeat(64)})).status,409);
    const engPatch = await h.call("PATCH","/v1/models/engine",{engine:"gpu"});
    assert.equal(engPatch.status,200);
    assert.match(engPatch.json().revision,/^[0-9a-f]{64}$/);
    const revPatch = await h.call("PATCH","/v1/models/engine",{model:"int8",expected_revision:engPatch.json().revision});
    assert.equal(revPatch.status,200);
    assert.equal(revPatch.json().model,"int8");
    assert.notEqual(revPatch.json().revision,engPatch.json().revision);
  } finally { h.close(); }
});
