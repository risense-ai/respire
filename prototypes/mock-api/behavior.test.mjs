import assert from "node:assert/strict";
import test from "node:test";
import "./fixture.js";
import {harness,local,proofHeaders} from "./http-harness.mjs";
import {validate,schemas} from "./contract-check.mjs";
import {extendFixture} from "./fixture-business.mjs";

const scopes = ["grants:read","grants:revoke","stats:read","query-log:read","reviews:read","sync-conflicts:read"];
const failure = status => e=>e.problem?.status === status;
const challenge = f => proofHeaders(f.request("POST","/preview/owner-challenge").data.challenge);
function owner(f,selected = scopes) {
  const {data} = f.request("POST","/v1/auth/handshake",{scopes:selected},challenge(f));
  return {authorization:"Bearer "+data.access_token};
}
function finish(f,op) {
  const frames = [1,2,3,4].map(()=>structuredClone(f.tick(op.operation_id)));
  assert.deepEqual(frames.map(s=>s.progress_percent),[25,50,75,100]);
  assert.equal(frames.at(-1).state,"completed");
  return frames;
}
test("all five scenarios replay CRUD, split, reviews, query aggregates and backup bytes",()=>{
  for (const name of globalThis.RespireFixture.scenarios) {
    function replay() {
      const f = globalThis.RespireFixture.create(name,{extend:extendFixture});
      const call = (method,path,body) => f.request(method,path,body).data;
      if (name === "empty") call("POST","/v1/host/transactions/login",{mode:"offline_keygen"});
      const auth = owner(f);
      const read = path=>f.request("GET",path,{},auth).data;
      const before = read("/v1/stats");
      const note = call("POST","/v1/memories",{content:"one two three four",title:"Fixture",tags:["synthetic"]});
      const receipt = call("GET","/v1/memories/receipts/"+note.operation_id);
      validate(receipt,schemas.MemoryWriteReceipt);
      assert.equal(receipt.memory_id,note.id);
      call("PATCH","/v1/memories/"+note.id,{title:"Changed",tags:[]});
      assert.equal(call("GET","/v1/memories/"+note.id).title,"Changed");
      assert.throws(()=>call("PATCH","/v1/memories/"+note.id,{content:12}),failure(400));
      const frames = finish(f,call("POST","/v1/organize/split",{memory_id:note.id}));
      const parts = call("GET","/v1/memories?limit=200").items;
      assert.equal(parts.find(m=>m.id === note.id).content,"one two");
      // The split child can fall outside the first page in the 1k fixture.
      const child = call("POST","/v1/memories/recall",{query:"three four"}).hits[0].memory;
      assert.equal(child.parent_id,note.id);
      const history = read("/v1/memories/"+note.id+"/reviews");
      assert.deepEqual(history.items.map(r=>r.action),["split","update","create"]);
      validate(history,schemas.MemoryReviewListResponse);
      call("POST","/v1/memories/recall",{query:"no-synthetic-match"});
      const log = read("/v1/query-log?limit=1");
      assert.equal(log.items.length,1); assert.equal(log.stats.total,2); assert.equal(log.stats.empty_candidates,1);
      validate(log,schemas.QueryLogResponse);
      const archive = call("GET","/v1/backups/export");
      assert.deepEqual(archive,call("GET","/v1/backups/export"));
      assert.equal(f.request("DELETE","/v1/memories/"+note.id).status,204);
      assert.throws(()=>call("GET","/v1/memories/"+note.id),failure(404));
      assert.equal(read("/v1/stats").local_total,before.local_total+2);
      assert.equal(read("/v1/stats").local_alive,before.local_alive+1);
      finish(f,call("POST","/v1/backups/import",archive));
      assert.equal(call("GET","/v1/memories/"+note.id).content,"one two");
      assert.throws(()=>call("POST","/v1/backups/import",new TextEncoder().encode("other data")),failure(400));
      return {auth,frames,history,log,archive,receipt};
    }
    assert.deepEqual(replay(),replay());
  }
});

for (const transport of ["direct fixture","HTTP adapter"]) {
  async function session() {
    const http = transport === "HTTP adapter" ? harness(60000) : null;
    const fixture = http ? null : globalThis.RespireFixture.create("multi-account",{extend:extendFixture});
    async function call(method,path,body,status = 200,headers = local) {
      if (http) {
        const response = await http.call(method,path+(path.includes("?") ? "&" : "?")+"scenario=multi-account",body,headers);
        assert.equal(response.status,status,response.text);
        return response.status === 204 ? undefined : response.json();
      }
      try {
        const response = fixture.request(method,path,body,headers);
        assert.equal(response.status,status);
        return structuredClone(response.data);
      } catch (error) {
        if (!error.problem) throw error;
        assert.equal(error.problem.status,status,error.message);
        return error.problem;
      }
    }
    const space = await call("POST","/v1/spaces",{name:"Business fixture"},201);
    await call("PATCH","/v1/spaces/"+space.id,{active:true});
    return {call,close:()=>http?.close(),space};
  }
  test(`${transport} derives receipts, merge, chain, tree, taxonomy, due reviews and audit from writes`,async()=>{
    const {call,close,space} = await session();
    try {
      const root = await call("POST","/v1/memories",{title:"Root",content:"Fixture root",category:"context"},201);
      const first = await call("POST","/v1/memories",{title:"First",content:"Shared research",parent_id:root.id},201);
      const second = await call("POST","/v1/memories",{title:"Second",content:"Shared observations",parent_id:root.id},201);
      const child = await call("POST","/v1/memories",{title:"Child",content:"Research detail",parent_id:first.id},201);
      assert.equal((await call("GET","/v1/memories/resolve?prefix="+child.id)).id,child.id);
      await call("GET","/v1/memories/resolve?prefix=draft-",undefined,409);
      const candidates = await call("POST","/v1/memories/candidates",{content:"Shared"});
      validate(candidates,schemas.MemoryCandidatesResponse);
      assert.deepEqual(candidates.merge.map(hit=>hit.entry.id).sort(),[first.id,second.id].sort());
      assert.equal((await call("GET","/v1/memories")).items.length,4);
      const chain = await call("GET","/v1/memories/"+child.id+"/chain");
      assert.deepEqual(chain.ancestors.map(item=>item.id),[root.id,first.id]);
      assert.deepEqual((await call("GET","/v1/tree?from="+root.id+"&depth=0")).nodes[0].children,[]);
      await call("POST","/v1/memories/"+first.id+"/retitle",{title:"Rejected",content:"Must not replace content"},400);
      assert.equal((await call("GET","/v1/memories/"+first.id)).title,"First");
      const renamed = await call("POST","/v1/memories/"+first.id+"/retitle",{title:"Renamed",operation_id:"retitle-1"});
      assert.equal((await call("GET","/v1/memories/"+first.id)).title,"Renamed");
      assert.equal(renamed.content,first.content);
      const receipt = await call("GET","/v1/memories/receipts/retitle-1");
      assert.equal(receipt.memory_id,first.id);
      await call("POST","/v1/memories/"+first.id+"/retitle",{title:"Rejected",operation_id:"retitle-1"},409);
      await call("POST","/v1/memories/"+first.id+"/retitle",{title:"Rejected",idempotency_key:"unsupported"},400);
      assert.equal((await call("GET","/v1/memories/"+first.id)).title,"Renamed");
      await call("POST","/v1/memories/merge",{ids:[first.id,"missing"],content:"Rejected"},404);
      assert.equal((await call("GET","/v1/memories")).items.length,4);
      const unchanged = await call("GET","/v1/memories/"+first.id);
      assert.deepEqual(await call("PATCH","/v1/memories/"+first.id,{operation_id:"empty-patch"}),unchanged);
      await call("GET","/v1/memories/receipts/empty-patch",undefined,404);
      for (const metadata of [{memory_contract:0},{summary:"Unsupported"},{source_refs:[]}])
        await call("POST","/v1/memories",{content:"Rejected metadata",...metadata},400);
      const moved = await call("PATCH","/v1/memories/"+child.id,{parent_id:second.id});
      assert.equal(moved.parent_id,second.id);
      const merged = await call("POST","/v1/memories/merge",{ids:[first.id,second.id],content:"Combined research"},201);
      assert.equal(merged.parent_id,root.id);
      validate(merged,schemas.MemoryItem);
      await call("GET","/v1/memories/"+first.id,undefined,404);
      assert.equal((await call("GET","/v1/memories/"+child.id)).parent_id,root.id);
      assert.equal((await call("GET","/v1/memories/receipts/"+merged.operation_id)).memory_id,merged.id);
      const tree = await call("GET","/v1/tree?from="+root.id);
      assert.equal(tree.nodes[0].children[0].id,merged.id);
      assert.deepEqual(tree.nodes[0].children[0].children,[]);
      assert.ok(tree.nodes[0].children.some(item=>item.id === child.id));
      assert.ok((await call("GET","/v1/taxonomy")).categories.some(category=>category.title === "context"));
      assert.match((await call("GET","/v1/prompt")).instructions,new RegExp(space.id));
      await call("PATCH","/v1/host/config",{language:"en",diary_mode:"manual"});
      assert.equal((await call("GET","/v1/agent-config")).diary_mode,"manual");
      const due = await call("POST","/v1/memories",{title:"Root",content:"Review expired evidence",project:"research",valid_until:"2026-01-01T00:00:00Z"},201);
      assert.deepEqual((await call("GET","/v1/reviews/due?project=research")).due.map(item=>item.id),[due.id]);
      assert.deepEqual((await call("GET","/v1/reviews/due?project=other")).due,[]);
      assert.deepEqual((await call("GET","/v1/organize/audit")).duplicate_titles,[{title:"Root",ids:[due.id,root.id]}]);
      assert.ok((await call("GET","/v1/organize/resort-status")).count > 0);
      await call("DELETE","/v1/memories/"+root.id,undefined,204);
      assert.deepEqual((await call("GET","/v1/organize/audit")).orphans.sort(),[merged.id,child.id].sort());
      await call("GET","/v1/memories/receipts/retitle-1?space_id=archive",undefined,404);
      assert.deepEqual(await call("GET","/v1/memories/receipts/retitle-1"),receipt);
      const branch = await call("POST","/v1/memories",{content:"Projected merge root"},201);
      const a = await call("POST","/v1/memories",{content:"Selected ancestor",parent_id:branch.id},201);
      const b = await call("POST","/v1/memories",{content:"Surviving ancestor",parent_id:a.id},201);
      const c = await call("POST","/v1/memories",{content:"Selected descendant",parent_id:b.id},201);
      const leaf = await call("POST","/v1/memories",{content:"Surviving child",parent_id:c.id},201);
      const replacement = await call("POST","/v1/memories/merge",{ids:[c.id,a.id],content:"Projected replacement"},201);
      assert.equal(replacement.parent_id,b.id);
      assert.equal((await call("GET","/v1/memories/"+b.id)).parent_id,branch.id);
      assert.equal((await call("GET","/v1/memories/"+leaf.id)).parent_id,b.id);
    } finally { close(); }
  });
  test(`${transport} binds diary fragments, query feedback and model progress to fixture state`,async()=>{
    const {call,close} = await session();
    try {
      const content = "Research "+String.fromCodePoint(0x1f642).repeat(600);
      const entry = await call("POST","/v1/diary",{date:"2026-11-23",content});
      const search = await call("GET","/v1/diary/search?query=Research&mode=lexical&max_chars=512");
      validate(search,schemas.DiaryFragmentResponse);
      assert.equal(search.semantic_ready,false);
      assert.equal(search.truncated,true);
      assert.equal([...search.items[0].text].length,512);
      assert.equal(search.items[0].end,512);
      assert.equal(search.items[0].source_id,entry.id);
      const url = "/v1/diary/fragment?source_id="+entry.id+"&fragment_id="+encodeURIComponent(search.items[0].fragment_id);
      const loaded = await call("GET",url);
      assert.equal(loaded.items[0].text,content);
      await call("GET",url+"&space_id=archive",undefined,404);
      await call("POST","/v1/diary",{date:entry.date,content:"Research revised"});
      const revised = (await call("GET",url)).items[0];
      assert.equal(revised.text,"Research revised");
      assert.notEqual(revised.source_version,loaded.items[0].source_version);
      const note = await call("POST","/v1/memories",{content:"Research feedback"},201);
      const recall = await call("POST","/v1/memories/recall",{query:"Research"});
      assert.deepEqual(recall.hits.map(hit=>hit.memory.id),[note.id]);
      const mark = {request_id:recall.request_id,ids:[note.id],good:true,source:"human"};
      const first = await call("POST","/v1/query-log/mark",mark);
      validate(first,schemas.QueryLogMarkResponse);
      assert.deepEqual(await call("POST","/v1/query-log/mark",mark),first);
      assert.ok((await call("POST","/v1/query-log/mark",{...mark,good:false})).revision > first.revision);
      await call("POST","/v1/query-log/mark",{...mark,ids:["not-a-candidate"]},400);
      await call("POST","/v1/query-log/mark",{...mark,space_id:"archive"},400);
      const challenge = await call("POST","/preview/owner-challenge",{});
      const lease = await call("POST","/v1/auth/handshake",{scopes},200,{...local,...proofHeaders(challenge.challenge)});
      const log = await call("GET","/v1/query-log",undefined,200,{authorization:"Bearer "+lease.access_token});
      assert.equal(log.items[0].good_count,0); assert.equal(log.stats.bad_total,1);
      assert.equal(log.items[0].adopted_count,0);
      assert.deepEqual(await call("GET","/v1/models/progress"),{active:false});
      const operation = await call("POST","/v1/models/downloads",{model_id:"granite-97m-r2"},202);
      assert.equal((await call("GET","/v1/models/progress")).id,operation.operation_id);
      assert.equal((await call("GET","/v1/operations/"+operation.operation_id)).progress_percent,0);
      await call("DELETE","/v1/operations/"+operation.operation_id,undefined,202);
      assert.deepEqual(await call("GET","/v1/models/progress"),{active:false});
    } finally { close(); }
  });
}
test("spaces isolate notes, members, plans and grants; active switches revoke owner leases",()=>{
  const f = globalThis.RespireFixture.create("multi-account");
  const call = (method,path,body)=>f.request(method,path,body).data;
  const auth = owner(f);
  const space = call("POST","/v1/spaces",{name:"Synthetic third"});
  call("POST","/v1/spaces/"+space.id+"/members",{identifier:"Reviewer",role:"viewer"});
  assert.equal(call("GET","/v1/spaces/"+space.id+"/members").members.length,2);
  assert.equal(call("GET","/v1/spaces/studio/members").members.length,1);
  assert.throws(()=>call("POST","/v1/spaces/"+space.id+"/members",{identifier:"Reviewer",role:"viewer"}),failure(409));
  assert.throws(()=>call("GET","/v1/memories/note-2?space_id=studio"),failure(404));
  const note = call("POST","/v1/memories",{space_id:space.id,content:"isolated content"});
  assert.equal(call("GET","/v1/memories?space_id="+space.id).items.length,1);
  assert.throws(()=>f.request("GET","/v1/stats?space_id=archive",{},auth),failure(403));
  assert.throws(()=>call("POST","/v1/organize/deepen/apply",{plan_id:"plan-archive"}),failure(409));
  const plan = call("POST","/v1/organize/deepen/plan",{space_id:"archive"});
  finish(f,call("POST","/v1/organize/deepen/apply",{plan_id:plan.plan_id}));
  for (const move of plan.moves) assert.equal(call("GET","/v1/memories/"+move.memory_id+"?space_id=archive").parent_id,move.new_parent_id);
  assert.throws(()=>call("POST","/v1/organize/deepen/apply",{plan_id:plan.plan_id}),failure(409));
  call("PATCH","/v1/spaces/"+space.id,{name:"Renamed",active:true});
  assert.equal(call("GET","/v1/spaces/"+space.id).name,"Renamed");
  assert.throws(()=>f.request("GET","/v1/stats",{},auth),failure(401));
  assert.throws(()=>call("DELETE","/v1/spaces/"+space.id),failure(409));
  call("PATCH","/v1/spaces/studio",{active:true});
  call("DELETE","/v1/spaces/"+space.id);
  assert.throws(()=>call("GET","/v1/spaces/"+space.id),failure(404));
  assert.throws(()=>call("GET","/v1/memories/"+note.id),failure(404));
});
test("owner fixture rejects bearer substitution, replay, bad scopes, expiry and identity changes",()=>{
  const fresh = ()=>globalThis.RespireFixture.create("multi-account");
  const f = fresh();
  assert.throws(()=>f.request("POST","/v1/auth/handshake",{scopes}),failure(401));
  for (const invalid of [[],["stats:read","stats:read"],["private:key"],"stats:read"]) {
    const proof = challenge(f);
    assert.throws(()=>f.request("POST","/v1/auth/handshake",{scopes:invalid},proof),failure(400));
    assert.throws(()=>f.request("POST","/v1/auth/handshake",{scopes},proof),failure(401));
  }
  const proof = challenge(f);
  const second = challenge(f);
  assert.notDeepEqual(proof,second);
  f.request("POST","/v1/auth/handshake",{scopes},second);
  f.request("POST","/v1/auth/handshake",{scopes},proof);
  assert.throws(()=>f.request("POST","/v1/auth/handshake",{scopes},proof),failure(401));
  const expired = challenge(f);
  f.advanceTime(30);
  assert.throws(()=>f.request("POST","/v1/auth/handshake",{scopes},expired),failure(401));
  const auth = owner(f,["stats:read"]);
  assert.throws(()=>f.request("GET","/v1/grants",{},auth),failure(403));
  assert.throws(()=>f.request("GET","/v1/stats",{},{authorization:auth.authorization.slice(7)}),failure(401));
  assert.throws(()=>f.request("GET","/v1/stats"),failure(401));
  validate(f.request("GET","/v1/stats",{},auth).data,schemas.LibraryStatsResponse);
  f.advanceTime(300);
  assert.throws(()=>f.request("GET","/v1/stats",{},auth),failure(401));
  for (const [method,path,body] of [
    ["POST","/v1/host/transactions/logout",{}],["POST","/preview/account",{id:"archive"}],
    ["PATCH","/v1/spaces/archive",{active:true}],["POST","/v1/host/transactions/login",{mode:"offline_keygen"}]
  ]) {
    const other = fresh(), token = owner(other), pending = challenge(other);
    other.request(method,path,body);
    assert.throws(()=>other.request("GET","/v1/stats",{},token),failure(401));
    assert.throws(()=>other.request("POST","/v1/auth/handshake",{scopes},pending),failure(401));
    if (path.endsWith("logout")) assert.throws(()=>challenge(other),failure(401));
    else assert.equal(other.request("GET","/v1/stats",{},owner(other)).status,200);
  }
});
test("account profiles and owned spaces are independent",()=>{
  const f = globalThis.RespireFixture.create("multi-account");
  const call = (method,path,body)=>f.request(method,path,body).data;
  const accounts = ()=>call("GET","/preview/library").accounts;
  const identity = ()=>call("GET","/v1/host/account").account_id;
  const active = ()=>call("GET","/v1/health").active_space_id;
  const spaceIds = ()=>call("GET","/v1/spaces").spaces.map(s=>s.id);
  const created = call("POST","/v1/spaces",{name:"Private studio notebook"});
  assert.deepEqual(accounts(),["studio","archive"]);
  assert.deepEqual(spaceIds(),["studio","archive",created.id]);
  assert.throws(()=>call("POST","/preview/account",{id:created.id}),failure(404));
  call("PATCH","/v1/spaces/"+created.id,{active:true});
  assert.equal(identity(),"studio");
  assert.equal(active(),created.id);
  call("POST","/preview/account",{id:"archive"});
  assert.equal(identity(),"archive");
  assert.equal(active(),"archive");
  assert.deepEqual(spaceIds(),["studio","archive"]);
  assert.throws(()=>call("GET","/v1/memories?space_id="+created.id),failure(404));
  assert.throws(()=>call("PATCH","/v1/spaces/"+created.id,{active:true}),failure(404));
  call("PATCH","/v1/spaces/studio",{active:true});
  assert.equal(identity(),"archive");
  assert.equal(active(),"studio");
  call("POST","/preview/account",{id:"studio"});
  assert.equal(active(),created.id);
  call("POST","/preview/account",{id:"archive"});
  assert.equal(active(),"studio");
  assert.deepEqual(accounts(),["studio","archive"]);

  const empty = globalThis.RespireFixture.create("empty");
  assert.equal(empty.request("GET","/v1/health").data.active_space_id,"demo");
  const offline = empty.request("POST","/v1/spaces",{name:"Offline notebook"}).data;
  empty.request("PATCH","/v1/spaces/"+offline.id,{active:true});
  const note = empty.request("POST","/v1/memories",{content:"Offline fixture note"}).data;
  assert.equal(empty.request("GET","/v1/host/account").data.account_id,null);
  assert.throws(()=>empty.request("GET","/v1/spaces/studio"),failure(404));
  empty.request("POST","/v1/host/transactions/login",{mode:"offline_keygen"});
  assert.equal(empty.request("GET","/v1/host/account").data.account_id,"studio");
  assert.equal(empty.request("GET","/v1/health").data.active_space_id,"studio");
  assert.deepEqual(empty.request("GET","/preview/library").data.accounts,["studio"]);
  assert.throws(()=>empty.request("GET","/v1/memories/"+note.id+"?space_id="+offline.id),failure(404));
  empty.request("POST","/v1/host/transactions/logout");
  assert.equal(empty.request("GET","/v1/health").data.active_space_id,offline.id);
  assert.deepEqual(empty.request("GET","/v1/memories").data.items,[note]);
});
for (const transport of ["direct fixture","HTTP adapter"]) {
  test(`${transport} isolates signed-out guests and restores the Studio selection on login`,async t=>{
    const scenario = "multi-account";
    const http = transport === "HTTP adapter" ? harness(60000) : null;
    const fixture = http ? null : globalThis.RespireFixture.create(scenario);
    if (http) t.after(http.close);
    async function call(method,path,body,status = 200,headers = {}) {
      let response;
      if (http) {
        const binary = body instanceof Uint8Array;
        const input = binary ? Buffer.from(body) : body;
        const responseUrl = path + (path.includes("?") ? "&" : "?") + "scenario=" + scenario;
        const wire = await http.call(method,responseUrl,input,{...local,...headers,
          ...(binary ? {"content-type":"application/octet-stream"} : {})});
        response = {status:wire.status,data:wire.headers["content-type"] === "application/octet-stream" ? wire.bytes : wire.bytes.length ? wire.json() : undefined};
      } else {
        try { response = fixture.request(method,path,body,{...local,...headers}); }
        catch (error) {
          if (!error.problem) throw error;
          response = {status:error.problem.status,data:error.problem};
        }
      }
      assert.equal(response.status,status,`${method} ${path}`);
      return response.data;
    }
    const login = "/v1/host/transactions/login", logout = "/v1/host/transactions/logout", account = "/v1/host/account";
    const memories = "/v1/memories", diary = "/v1/diary", spaces = "/v1/spaces", stats = "/v1/stats";
    const backups = "/v1/backups/", switchAccount = "/preview/account", challengePath = "/preview/owner-challenge";
    const handshake = "/v1/auth/handshake", scope = {scopes:["stats:read"]};
    const issue = async()=>proofHeaders((await call("POST",challengePath,{})).challenge);
    const exchange = async proof=>({authorization:"Bearer " + (await call("POST",handshake,scope,200,proof)).access_token});
    const active = async()=>(await call("GET","/v1/health")).active_space_id;
    const privateSpace = await call("POST",spaces,{name:"Private Studio fixture"},201);
    const spacePath = spaces + "/" + privateSpace.id, query = "?space_id=" + privateSpace.id;
    await call("PATCH",spacePath,{active:true});
    assert.equal(await active(),privateSpace.id);
    const content = "synthetic private fixture marker";
    const note = await call("POST",memories,{content},201);
    const record = memories + "/" + note.id;
    const entry = await call("POST",diary,{date:"2026-11-23",content});
    const archive = await call("GET",backups+"export");
    const split = await call("POST","/v1/organize/split",{memory_id:note.id},202);
    const operation = "/v1/operations/" + split.operation_id;
    const studioAuth = await exchange(await issue());
    const studioProof = await issue();
    assert.equal((await call("GET",stats,undefined,200,studioAuth)).local_total,1);

    await call("POST",switchAccount,{id:"archive"});
    assert.equal((await call("GET",account)).account_id,"archive");
    assert.equal(await active(),"archive");
    await call("GET",record+query,undefined,404);
    const usedProof = await issue(), archiveAuth = await exchange(usedProof), pendingProof = await issue();
    await call("GET",stats,undefined,200,archiveAuth);
    await call("GET","/v1/grants",undefined,403,archiveAuth);
    await call("POST",handshake,scope,401,usedProof);
    await call("POST",logout);

    assert.deepEqual(await call("GET",account),{signed_in:false,account_id:null,transaction_state:"none"});
    assert.equal(await active(),undefined);
    assert.deepEqual(await call("GET",spaces),{spaces:[]});
    assert.deepEqual(await call("GET",memories),{items:[],next_cursor:null});
    assert.deepEqual(await call("GET",diary),{entries:[]});
    assert.deepEqual(await call("POST",memories+"/recall",{query:content}),{hits:[],request_id:null});
    for (const [method,path,body] of [
      ["GET",record],["GET",record+query],["GET",memories+query],["GET",memories+"?space_id=studio"],
      ["POST",memories,{space_id:privateSpace.id,content}], ["PATCH",record,{content:"guest edit"}],
      ["PATCH",record+query,{content:"guest edit"}],["DELETE",record+query],
      ["GET",diary+query],["POST",diary,{space_id:privateSpace.id,date:entry.date,content:"guest entry"}],
      ["POST",memories+"/recall",{space_id:privateSpace.id,query:content}],
      ["GET",spacePath],["PATCH",spacePath,{active:true,name:"Guest rename"}],["DELETE",spacePath],
      ["GET",spacePath+"/members"],["POST",spacePath+"/members",{identifier:"Guest fixture",role:"viewer"}],
      ["GET",backups+"export"+query],["POST",backups+"import"+query,archive],["GET",operation],["DELETE",operation]
    ]) await call(method,path,body,404);
    if (http) await call("GET",operation+"/events",undefined,404);
    for (const [method,path,body] of [
      ["POST",memories,{content}],["POST",diary,{date:entry.date,content}],
      ["GET","/v1/sync/status"],
      ["GET",backups+"export"],["POST",backups+"import",archive]
    ]) assert.equal((await call(method,path,body,409)).code,"no_active_space");
    assert.deepEqual((await call("GET","/preview/library")).operations,[]);
    await call("POST","/v1/sync/trigger",undefined,401);
    await call("POST",switchAccount,{id:"studio"},401);
    await call("POST",challengePath,{},401);
    await call("POST",handshake,scope,401,pendingProof);
    for (const auth of [{},studioAuth,archiveAuth]) await call("GET",stats,undefined,401,auth);

    const demo = await call("POST",spaces,{name:"Guest demo fixture"},201);
    assert.equal((await call("GET","/v1/sync/status")).state,"offline");
    assert.equal(await active(),demo.id);
    assert.deepEqual((await call("GET",spaces)).spaces.map(space=>space.id),[demo.id]);
    await call("POST",backups+"import",archive,400);
    await call("POST",login,{mode:"offline_keygen"});
    assert.deepEqual(await call("GET",account),{signed_in:true,account_id:"studio",transaction_state:"none"});
    assert.equal(await active(),privateSpace.id);
    assert.deepEqual(await call("GET",record),note);
    assert.deepEqual((await call("GET",memories)).items,[note]);
    assert.deepEqual((await call("GET",diary)).entries,[entry]);
    assert.equal((await call("GET",spacePath)).name,privateSpace.name);
    assert.equal((await call("GET",spacePath+"/members")).members.length,1);
    assert.equal((await call("DELETE",operation,undefined,202)).state,"cancelled");
    await call("GET",spaces+"/"+demo.id,undefined,404);
    await call("POST",handshake,scope,401,studioProof);
    await call("GET",stats,undefined,401,studioAuth);
    assert.equal((await call("GET",stats,undefined,200,await exchange(await issue()))).local_total,1);
    await call("POST",switchAccount,{id:"archive"});
    assert.equal(await active(),"archive");
    await call("GET",stats,undefined,401,archiveAuth);
  });
}
test("grant revocation retains metadata and conflicts retain exact decimal revisions",()=>{
  const f = globalThis.RespireFixture.create("multi-account",{extend:extendFixture}), auth = owner(f);
  const call = (method,path)=>f.request(method,path,{},auth);
  const grant = call("GET","/v1/grants").data.items[0];
  assert.ok(f.request("GET","/v1/health").data.capabilities.includes("grants.v1.create"));
  assert.ok(!globalThis.RespireFixture.create("multi-account").request("GET","/v1/health").data.capabilities.includes("grants.v1.create"));
  assert.throws(()=>f.request("POST","/v1/grants?unexpected=1",{root_id:"00000000-0000-4000-8000-000000000002",label:"Bad query"},challenge(f)),failure(400));
  assert.equal(call("GET","/v1/grants").data.items.length,1);
  const createProof = challenge(f);
  const created = f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"Field reader"},createProof);
  assert.equal(created.status,201);
  assert.ok(created.data.token);
  assert.throws(()=>f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"Replay"},createProof),failure(401));
  assert.equal(call("GET","/v1/grants").data.items.length,2);
  assert.equal(f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"\u4e2d".repeat(42)},challenge(f)).status,201);
  assert.throws(()=>f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"\u4e2d".repeat(43)},challenge(f)),failure(400));
  assert.throws(()=>f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000099",label:"Missing"},challenge(f)),failure(404));
  const emptyFixture = globalThis.RespireFixture.create("empty",{extend:extendFixture});
  emptyFixture.request("POST","/v1/host/transactions/login",{mode:"offline_keygen"});
  assert.throws(()=>emptyFixture.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"Empty"},challenge(emptyFixture)),failure(404));
  const wrongSpace = globalThis.RespireFixture.create("multi-account",{extend:extendFixture});
  wrongSpace.request("PATCH","/v1/spaces/archive",{active:true});
  assert.throws(()=>wrongSpace.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"Wrong space"},challenge(wrongSpace)),failure(404));
  for (const id of [grant.id,grant.id,"00000000-0000-4000-8000-000000000099"])
    assert.equal(call("DELETE","/v1/grants/"+id).status,204);
  assert.equal(call("GET","/v1/grants").data.items[0].revoked,true);
  assert.equal(call("GET","/v1/stats").data.remote_configured,true);
  assert.equal(f.request("GET","/v1/sync/status").data.remote_configured,true);
  const lightBeforeDelete = f.request("GET","/v1/status/light").data;
  assert.equal(lightBeforeDelete.memory_count,500);
  assert.equal(lightBeforeDelete.local_total,500);
  assert.throws(()=>call("DELETE","/v1/grants/0000"),failure(400));
  const pending = call("GET","/v1/sync/conflicts").data;
  assert.equal(pending.items[0].revision,"9007199254740993");
  assert.equal(pending.items.length,1);
  assert.equal(call("GET","/v1/sync/conflicts?include_processed=true").data.items.length,2);
  assert.equal(call("GET","/v1/sync/conflicts?memory_id=note-3").data.items.length,0);
  validate(pending,schemas.SyncConflictListResponse);
  assert.equal(f.request("DELETE","/v1/memories/note-1").status,204);
  const lightAfterDelete = f.request("GET","/v1/status/light").data;
  assert.equal(lightAfterDelete.memory_count,499);
  assert.equal(lightAfterDelete.local_total,500);
  assert.equal(f.request("DELETE","/v1/memories/00000000-0000-4000-8000-000000000002").status,204);
  assert.throws(()=>f.request("POST","/v1/grants",{root_id:"00000000-0000-4000-8000-000000000002",label:"Deleted"},challenge(f)),failure(404));
});
test("active model probe advertises capability and rejects invalid requests",()=>{
  const f = globalThis.RespireFixture.create("multi-account",{extend:extendFixture});
  const catalog = f.request("GET","/v1/models/catalog").data;
  const activeEntry = catalog.models.find(m=>m.id === catalog.active_model_id);
  const probe = f.request("POST","/v1/models/active/probe",{text:"bench"});
  assert.equal(probe.status,200);
  assert.equal(probe.data.ready,true);
  assert.equal(probe.data.model,activeEntry.id);
  assert.equal(probe.data.dimensions,activeEntry.dimensions);
  assert.equal(probe.data.cpu_node_fallback,"not_applicable");
  assert.ok(f.request("GET","/v1/health").data.capabilities.includes("models.v1.active_probe"));
  assert.ok(!globalThis.RespireFixture.create("multi-account").request("GET","/v1/health").data.capabilities.includes("models.v1.active_probe"));
  assert.throws(()=>f.request("POST","/v1/models/active/probe?extra=1",{}),failure(400));
  assert.throws(()=>f.request("POST","/v1/models/active/probe",{unknown:true}),failure(400));
  assert.throws(()=>f.request("POST","/v1/models/active/probe",{text:null}),failure(400));
});
test("index rebuild advertises capability, enforces conflict, and rejects invalid requests",()=>{
  const f = globalThis.RespireFixture.create("multi-account",{extend:extendFixture});
  const finishRebuild = () => { const op = f.request("POST","/v1/index/rebuild",{}); assert.equal(op.status,202); return finish(f,op.data).at(-1).result; };
  const cancelled = f.request("POST","/v1/index/rebuild",{}); assert.equal(cancelled.status,202);
  assert.equal(f.request("DELETE","/v1/operations/"+cancelled.data.operation_id).status,202);
  assert.equal(f.tick(cancelled.data.operation_id).state,"cancelled");
  const preempted = f.request("POST","/v1/index/rebuild",{}); assert.equal(preempted.status,202);
  const dl = f.request("POST","/v1/models/downloads",{model_id:"granite-97m-r2"}); assert.equal(dl.status,202);
  assert.equal(f.request("GET","/v1/operations/"+preempted.data.operation_id).data.state,"cancelled");
  finish(f,dl.data);
  assert.deepEqual(finishRebuild(),{reembedded:500,dims:768});
  assert.deepEqual(finishRebuild(),{reembedded:0,dims:768});
  const created = f.request("POST","/v1/memories",{content:"new pending memory",title:"Rebuild delta"}).data;
  assert.equal(finishRebuild().reembedded,1);
  for (const patch of [{content:"edited pending memory"},{title:"edited pending title"},{tags:["changed"]},{title:"A:B",content:"C"},{title:"A",content:"B:C"}]) {
    f.request("PATCH","/v1/memories/"+created.id,patch);
    assert.equal(finishRebuild().reembedded,1);
  }
  const archive = f.request("GET","/v1/backups/export").data;
  f.request("PATCH","/v1/memories/"+created.id,{content:"before backup restore"});
  assert.equal(finishRebuild().reembedded,1);
  const restored = f.request("POST","/v1/backups/import",archive,{...local,"content-type":"application/octet-stream"});
  assert.equal(restored.status,202);
  finish(f,restored.data);
  assert.equal(finishRebuild().reembedded,1);
  assert.equal(finishRebuild().reembedded,0);
  f.request("DELETE","/v1/memories/"+created.id);
  f.request("POST","/v1/memories",{content:"replacement memory",title:"Replacement"});
  assert.equal(finishRebuild().reembedded,1);
  assert.ok(f.request("GET","/v1/health").data.capabilities.includes("index.v1.rebuild"));
  assert.ok(!globalThis.RespireFixture.create("multi-account").request("GET","/v1/health").data.capabilities.includes("index.v1.rebuild"));
  assert.throws(()=>f.request("POST","/v1/index/rebuild?extra=1",{}),failure(400));
  assert.throws(()=>f.request("POST","/v1/index/rebuild",{unknown:true}),failure(400));
  f.request("POST","/v1/models/downloads",{model_id:"granite-97m-r2"});
  assert.throws(()=>f.request("POST","/v1/index/rebuild",{}),failure(409));
});
test("cancelled operations retain data and stale organize targets fail explicitly",()=>{
  const f = globalThis.RespireFixture.create("rich-1k");
  const call = (method,path,body)=>f.request(method,path,body).data;
  const before = structuredClone(call("GET","/v1/memories/note-1"));
  const split = call("POST","/v1/organize/split",{memory_id:"note-1"});
  call("DELETE","/v1/operations/"+split.operation_id);
  assert.equal(f.tick(split.operation_id).state,"cancelled");
  assert.deepEqual(call("GET","/v1/memories/note-1"),before);
  const plan = call("POST","/v1/organize/deepen/plan",{});
  const apply = call("POST","/v1/organize/deepen/apply",{plan_id:plan.plan_id});
  call("DELETE","/v1/memories/"+plan.moves[0].memory_id);
  const final = [1,2,3,4].map(()=>f.tick(apply.operation_id)).at(-1);
  assert.equal(final.state,"failed"); assert.equal(final.error.code,"stale_plan");
  for (const [mode,state] of [["browser_oauth","login_pending"],["recovery","recovery_pending"]]) {
    call("POST","/v1/host/transactions/login",{mode});
    assert.equal(call("GET","/v1/host/account").transaction_state,state);
  }
  const sync = call("POST","/v1/sync/trigger");
  assert.equal(f.request("GET","/v1/stats",{},owner(f)).data.remote_configured,true);
  assert.equal(call("GET","/v1/sync/status").remote_configured,true);
  assert.equal(call("GET","/v1/sync/status").state,"syncing");
  finish(f,sync); assert.equal(call("GET","/v1/sync/status").state,"idle");
});

test("HTTP byte export and restore change synthetic state after asynchronous completion",async()=>{
  const h = harness();
  try {
    const original = (await h.call("GET","/v1/memories/note-1")).json();
    const archive = await h.call("GET","/v1/backups/export");
    assert.equal(archive.headers["content-type"],"application/octet-stream");
    await h.call("PATCH","/v1/memories/note-1",{content:"changed"});
    const op = await h.call("POST","/v1/backups/import",archive.bytes,{...local,"content-type":"application/octet-stream"});
    assert.equal(op.status,202);
    await h.call("GET","/v1/operations/"+op.json().operation_id+"/events");
    assert.deepEqual((await h.call("GET","/v1/memories/note-1")).json(),original);
    assert.equal((await h.call("POST","/v1/host/transactions/login?scenario=empty",{mode:"offline_keygen"})).status,200);
    assert.equal((await h.call("POST","/v1/backups/import?scenario=empty",archive.bytes,{...local,"content-type":"application/octet-stream"})).status,400);
    for (const hdr of [{authorization:local.authorization},local]) {
      const r = await h.call("POST","/v1/models/active/probe",undefined,hdr);
      assert.equal(r.status,200); assert.equal(r.json().ready,true);
    }
    for (const [bodyArg,hdr] of [[undefined,{authorization:local.authorization}],[undefined,local],[{},{authorization:local.authorization,"content-type":"Application/JSON; charset=utf-8"}]]) {
      const r = await h.call("POST","/v1/index/rebuild",bodyArg,hdr);
      assert.equal(r.status,202);
      await h.call("GET","/v1/operations/"+r.json().operation_id+"/events");
    }
    assert.equal((await h.call("POST","/v1/index/rebuild",{},{authorization:local.authorization,"content-type":"text/plain"})).status,415);
  } finally { h.close(); }
});

test("session import preview and apply share cursor state and validate filters",()=>{
  const f = globalThis.RespireFixture.create("rich-1k",{extend:extendFixture});
  for (const q of ["?extra=1","?since=","?id=codex&id=bad"]) assert.throws(()=>f.request("GET","/v1/sessions/import/preview"+q),failure(400));
  for (const b of [{id:"unknown-platform"},{since:""},{since:"not-a-date"},{since:"2h"},{limit:"1"},{cwd:false},{since:"2099-01-01",limit:null},{id:null}])
    assert.throws(()=>f.request("POST","/v1/sessions/import/apply",b),failure(400));
  assert.throws(()=>f.request("POST","/v1/sessions/import/apply?extra=1",{}),failure(400));
  assert.equal(f.request("POST","/v1/sessions/import/apply",{since:"2099-01-01"}).data.imported,0);
  assert.equal(f.request("GET","/v1/sessions/import/preview?since=yesterday").data.scanned,0);
  const before = f.request("GET","/v1/sessions/import/preview?since=2026-10-01").data;
  assert.equal(before.pending,1); assert.equal(before.skipped_imported,0);
  const applied = f.request("POST","/v1/sessions/import/apply",{id:"codex",since:"2026-10-01"}).data;
  assert.equal(applied.imported,1); assert.equal(applied.skipped_imported,0);
  const after = f.request("GET","/v1/sessions/import/preview").data;
  assert.equal(after.pending,0); assert.equal(after.skipped_imported,1);
  const again = f.request("POST","/v1/sessions/import/apply",{}).data;
  assert.equal(again.imported,0); assert.equal(again.skipped_imported,1);
});
test("organize classify validates request filters and root resolution",()=>{
  const f = globalThis.RespireFixture.create("rich-1k",{extend:extendFixture});
  assert.throws(()=>f.request("POST","/v1/organize/classify?extra=1",{}),failure(400));
  for (const b of [{limit:0},{backend:"bad"},{auto:"yes"},{limit:null},{root:null,auto:true}])
    assert.throws(()=>f.request("POST","/v1/organize/classify",b),failure(400));
  assert.throws(()=>f.request("POST","/v1/organize/classify",{root:"missing-root"}),failure(404));
  const sample = f.request("GET","/v1/memories?limit=1").data.items[0];
  assert.throws(()=>f.request("POST","/v1/organize/classify",{root:sample.id.slice(0,4)}),failure(404));
  assert.equal(f.request("POST","/v1/organize/classify",{root:` #${sample.id.slice(0,8)} `,backend:"jev"}).data.backend,"typesafe");
  assert.equal(f.request("POST","/v1/organize/classify",{root:` ${sample.title} `}).data.mode,"standard");
  const res = f.request("POST","/v1/organize/classify",{backend:"ds",auto:true}).data;
  assert.equal(res.mode,"auto"); assert.equal(res.backend,"ds"); assert.equal(res.applied,0);
});
test("memory share preview and import enforce payload, parent, and conflict contracts", async ()=>{
  const f = globalThis.RespireFixture.create("rich-1k",{extend:extendFixture});
  const payload = JSON.stringify({v:1,kind:"subtree",root_title:"Shared Note",items:[{id:"s1",kind:"context",title:"Note One",content:"body"}]});
  const bad = JSON.stringify({v:2,items:[]});
  assert.throws(()=>f.request("POST","/v1/memories/share/preview",{payload:bad}),failure(400));
  const preview = f.request("POST","/v1/memories/share/preview",{payload,title:"Custom"}).data;
  assert.equal(preview.root_title,"Custom"); assert.equal(preview.count,1);
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload,parent:"missing-id"}),failure(404));
  f.request("POST","/v1/memories",{title:"Note One",content:"existing"});
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload}),failure(409));
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload,force:"false"}),failure(400));
  const selfRel = JSON.stringify({v:1,kind:"subtree",items:[{id:"s1",title:"Self",content:"body",see_also:["s1"]}]});
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:selfRel,force:true}),failure(400));
  assert.throws(()=>f.request("POST","/v1/memories/share/preview",{payload:JSON.stringify({v:1,items:[]})}),failure(400));
  assert.throws(()=>f.request("POST","/v1/memories/share/preview",{payload:JSON.stringify({v:1,items:[null]})}),failure(400));
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:JSON.stringify({v:1,items:[{id:"s1",kind:"context",content:42}]}),force:true}),failure(400));
  const countBefore = f.request("GET","/v1/memories").data.items.length;
  for (const badField of [{parent_id:42},{importance:42},{see_also:42}]) {
    const badItemPayload = JSON.stringify({v:1,items:[{id:"s1",content:"ok"},{id:"s2",content:"bad",...badField}]});
    assert.throws(()=>f.request("POST","/v1/memories/share/preview",{payload:badItemPayload}),failure(400));
    assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:badItemPayload,force:true}),failure(400));
  }
  const badKindPayload = JSON.stringify({v:1,kind:"subtree",items:[{id:"s1",kind:"context",content:"ok"},{id:"s2",content:"bad",kind:"invalid-kind"}]});
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:badKindPayload,force:true}),failure(400));
  const missingKindPayload = JSON.stringify({v:1,kind:"subtree",items:[{id:"s1",kind:"context",content:"ok"},{id:"s2",content:"bad"}]});
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:missingKindPayload,force:true}),failure(400));
  const badRootTitle = JSON.stringify({v:1,kind:"subtree",root_title:42,items:[{id:"s1",kind:"context",content:"ok"},{id:"s2",kind:"context",content:"ok2"}]});
  assert.throws(()=>f.request("POST","/v1/memories/share/preview",{payload:badRootTitle}),failure(400));
  assert.throws(()=>f.request("POST","/v1/memories/share/import",{payload:badRootTitle,force:true}),failure(400));
  assert.equal(f.request("GET","/v1/memories").data.items.length,countBefore);
  const forced = f.request("POST","/v1/memories/share/import",{payload,force:true}).data;
  assert.equal(forced.imported,1);
  const attached = f.request("POST","/v1/memories/share/import",{payload,parent:"note-1"}).data;
  assert.equal(attached.imported,1); assert.equal(attached.parent,"note-1");
  const { gzipSync } = await import("node:zlib");
  const encoded = "1MEMSHARE1:" + gzipSync(Buffer.from(JSON.stringify({
    v: 1, kind: "subtree", root_title: "Tree",
    items: [
      { id: "r1", kind: "context", title: "Root", content: "root body" },
      { id: "c1", kind: "context", title: "Child", content: "child body", parent_id: "r1" },
      { id: "s1", kind: "context", title: "Empty", content: "   " },
      { id: "o1", kind: "context", title: "Orphan", content: "orphan body", parent_id: "s1" }
    ]
  }))).toString("base64");
  const wrapped = `-----BEGIN respire SHARE-----\n${encoded}\n-----END respire SHARE-----`;
  const wrappedPreview = f.request("POST","/v1/memories/share/preview",{payload:wrapped}).data;
  assert.equal(wrappedPreview.count,4);
  const treeRes = f.request("POST","/v1/memories/share/import",{payload:wrapped,parent:"note-1",force:true}).data;
  assert.equal(treeRes.imported,3); assert.equal(treeRes.skipped,1);
  assert.equal(treeRes.reattached,1); assert.equal(treeRes.orphaned,1);
  const stored = f.request("GET","/v1/memories").data.items;
  const importedRoot = stored.find(m => m.title === "Root");
  const importedChild = stored.find(m => m.title === "Child");
  const importedOrphan = stored.find(m => m.title === "Orphan");
  assert.equal(importedRoot.parent_id,"note-1");
  assert.equal(importedChild.parent_id,importedRoot.id);
  assert.equal(importedOrphan.parent_id,"note-1");
  const reExport = f.request("GET",`/v1/memories/share?root=${importedRoot.id}`).data;
  assert.equal(reExport.count,2);
  const reImported = f.request("POST","/v1/memories/share/import",{payload:reExport.payload,parent:"note-2",force:true}).data;
  assert.equal(reImported.imported,2); assert.equal(reImported.reattached,1);
  const afterReImport = f.request("GET","/v1/memories").data.items;
  const reRoot = afterReImport.find(m => m.parent_id === "note-2" && m.title === "Root");
  const reChild = afterReImport.find(m => m.parent_id === reRoot?.id && m.title === "Child");
  assert.ok(reRoot && reChild);

  const literalPrefix = JSON.stringify({v:1,kind:"subtree",root_title:"Literal",items:[{id:"l1",kind:"context",title:"LiteralPrefix",content:"1MEMSHARE1: example"}]});
  assert.equal(f.request("POST","/v1/memories/share/preview",{payload:literalPrefix}).data.count,1);
  assert.equal(f.request("POST","/v1/memories/share/import",{payload:literalPrefix,force:true}).data.imported,1);

  const embeddedEncoded = JSON.stringify({v:1,kind:"subtree",root_title:"Outer",items:[{id:"e1",kind:"context",title:"OuterItem",content:`Contains ${encoded}`}]});
  assert.equal(f.request("POST","/v1/memories/share/import",{payload:embeddedEncoded,force:true}).data.imported,1);

  const competingPrompt = `Earlier share: ${encoded}\n-----BEGIN respire SHARE-----\n1MEMSHARE1:${gzipSync(Buffer.from(JSON.stringify({v:1,kind:"subtree",root_title:"MarkedOnly",items:[{id:"m1",kind:"context",title:"MarkedOnlyItem",content:"marked body"}]}))).toString("base64")}\n-----END respire SHARE-----`;
  const competingRes = f.request("POST","/v1/memories/share/import",{payload:competingPrompt,force:true}).data;
  assert.equal(competingRes.root_title,"MarkedOnly"); assert.equal(competingRes.imported,1);

  const decisionShare = JSON.stringify({v:1,kind:"subtree",root_title:"Decide",items:[{id:"d1",kind:"decision",title:"DecisionKeep",content:"keep decision kind"}]});
  assert.equal(f.request("POST","/v1/memories/share/import",{payload:decisionShare,force:true}).data.imported,1);
  const decItem = f.request("GET","/v1/memories").data.items.find(m => m.title === "DecisionKeep");
  assert.equal(decItem.kind,"decision");
  const decExport = JSON.parse(f.request("GET",`/v1/memories/share?root=${decItem.id}`).data.payload);
  assert.equal(decExport.items[0].kind,"decision");
});
