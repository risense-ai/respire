import assert from "node:assert/strict";
import test from "node:test";
import {methods,validate} from "./contract-check.mjs";
import {harness,local,proofHeaders} from "./http-harness.mjs";

const routes = ["/v1/library/create","/v1/library/migrate"];
function check(response, status, key) {
  assert.equal(response.status,status,response.text);
  const mapping = methods.get(key).responses[status] ?? methods.get(key).responses.default;
  assert.equal(response.headers["content-type"],mapping.media);
  validate(response.json(),mapping.schema);
  if (status >= 400) assert.equal(response.json().status,status);
  return response.json();
}
async function health(h, scenario = "empty", headers = local) {
  return check(await h.call("GET","/v1/health?scenario="+scenario,undefined,headers),200,"GET /v1/health");
}
function destination({instance_id,generation,data_dir}) { return {instance_id,generation,data_dir}; }
function configured(scenario, state) { return harness(2,{libraryStates:{[scenario]:state}}); }

test("empty initialized libraries refuse both transitions with a current destination",async()=>{
  const h = harness();
  try {
    assert.equal((await h.call("GET","/v1/status/light?scenario=empty")).json().memory_count,0);
    const before = await health(h);
    assert.equal(before.readiness.local,"ready");
    for (const route of routes) {
      const response = await h.call("POST",route+"?scenario=empty",destination(before));
      assert.equal(check(response,409,"POST "+route).code,"library_conflict");
    }
    assert.deepEqual(await health(h),before);
  } finally { h.close(); }
});

for (const [scenario,state,route,status] of [
  ["empty",{local:"uninitialized"},routes[0],201],
  ["multi-account",{local:"locked",migrationCredentials:true},routes[1],200]
]) test(`explicit ${state.local} fixture transitions once and preserves its selected content`,async()=>{
  const h = configured(scenario,state);
  const suffix = "?scenario="+scenario;
  try {
    const before = await health(h,scenario);
    assert.equal(before.status,"degraded");
    assert.equal(before.readiness.local,state.local);
    assert.equal(before.readiness.migration,state.local === "locked" ? "required" : "unknown");
    assert.equal(before.store_ready,false);
    for (const capability of ["readiness.v1","library.create.v1","library.migrate.v1"])
      assert.ok(before.capabilities.includes(capability));
    const paths = ["/v1/memories?limit=200&scenario="+scenario,"/v1/diary"+suffix,"/preview/scope"+suffix];
    const preserved = await Promise.all(paths.map(async path=>(await h.call("GET",path)).json()));
    const archive = await h.call("GET","/v1/backups/export"+suffix);
    assert.equal(archive.status,200);
    if (scenario === "multi-account") {
      assert.ok(preserved[0].items.length > 0);
      assert.ok(preserved[1].entries.length > 0);
    }
    const body = destination(before);
    validate(body,methods.get("POST "+route).requestSchema);
    assert.deepEqual(check(await h.call("POST",route+suffix,body),status,"POST "+route),{local:"ready"});
    const after = await health(h,scenario);
    assert.equal(after.store_ready,true);
    assert.equal(after.status,"ready");
    assert.deepEqual(after.readiness,{local:"ready",migration:"none",sync:"unbound"});
    assert.equal(after.generation,before.generation+1);
    assert.deepEqual(await Promise.all(paths.map(async path=>(await h.call("GET",path)).json())),preserved);
    assert.deepEqual((await h.call("GET","/v1/backups/export"+suffix)).bytes,archive.bytes);
    for (const candidate of routes)
      assert.equal(check(await h.call("POST",candidate+suffix,destination(after)),409,"POST "+candidate).code,"library_conflict");
    assert.equal((await health(h,"rich-1k")).generation,0);
    assert.equal((await health(h,"rich-1k")).readiness.local,"ready");
    const saved = await h.call("POST","/v1/memories"+suffix,{content:"Local admission follow-up",title:"Synthetic"});
    assert.equal(saved.status,201);
    const loaded = await h.call("GET","/v1/memories/"+saved.json().id+suffix);
    assert.equal(loaded.status,200);
    assert.equal(loaded.json().content,"Local admission follow-up");
  } finally { h.close(); }
});

test("library requests enforce schemas, media, bearer and destination identity without mutation",async()=>{
  for (const [route,initial] of [[routes[0],"uninitialized"],[routes[1],"locked"]]) {
    const h = configured("multi-account",{local:initial,migrationCredentials:true});
    const url = route+"?scenario=multi-account", key = "POST "+route;
    try {
      const before = await health(h,"multi-account"), body = destination(before);
      for (const malformed of [{},{...body,generation:-1},{...body,generation:0.5},{...body,generation:"0"},
        {...body,instance_id:null},{...body,data_dir:2},{...body,extra:true},[],null]) {
        assert.throws(()=>validate(malformed,methods.get(key).requestSchema));
        check(await h.call("POST",url,malformed),400,key);
      }
      for (const field of ["instance_id","generation","data_dir"]) {
        const stale = {...body,[field]:field === "generation" ? body.generation+1 : "other"};
        validate(stale,methods.get(key).requestSchema);
        assert.equal(check(await h.call("POST",url,stale),409,key).code,"library_conflict");
      }
      for (const authorization of [undefined,"Bearer wrong","bearer synthetic-preview-only"]) {
        const response = await h.call("POST",url,body,{"content-type":"application/json",authorization});
        check(response,401,key);
        assert.equal(response.headers["www-authenticate"],"Bearer");
      }
      for (const type of [undefined,"text/plain","application/octet-stream"])
        check(await h.call("POST",url,body,{...local,"content-type":type}),415,key);
      check(await h.call("POST",url,Buffer.from("{")),400,key);
      check(await h.call("POST",url,body,{...local,cookie:"synthetic=true"}),400,key);
      check(await h.call("POST",url,body,{...local,origin:"http://127.0.0.1:4173"}),400,key);
      check(await h.call("POST",url+"&unexpected=true",body),400,key);
      const challenge = (await h.call("POST","/preview/owner-challenge?scenario=multi-account",{})).json().challenge;
      const owner = await h.call("POST","/v1/auth/handshake?scenario=multi-account",{scopes:["stats:read"]},
        {...local,...proofHeaders(challenge)});
      assert.equal(owner.status,200);
      check(await h.call("POST",url,body,{...local,authorization:"Bearer "+owner.json().access_token}),401,key);
      assert.deepEqual(await health(h,"multi-account"),before);
      const publicHealth = await health(h,"multi-account",{});
      for (const privateField of ["readiness","data_dir","generation","store_ready"])
        assert.equal(Object.hasOwn(publicHealth,privateField),false);
    } finally { h.close(); }
  }
});

test("scope changes invalidate the old destination and preview scope",async()=>{
  const h = configured("multi-account",{local:"locked",migrationCredentials:true});
  try {
    const before = await health(h,"multi-account");
    const oldScope = (await h.call("GET","/preview/scope?scenario=multi-account")).json();
    assert.equal((await h.call("PATCH","/v1/spaces/archive?scenario=multi-account",{active:true})).status,200);
    const url = routes[1]+"?scenario=multi-account", key = "POST "+routes[1];
    check(await h.call("POST",url,destination(before)),409,key);
    check(await h.call("POST",url,destination(before),{...local,"x-preview-scope":String(oldScope.generation)}),409,key);
    const current = await health(h,"multi-account");
    assert.ok(current.generation > before.generation);
    assert.equal(current.readiness.local,"locked");
    check(await h.call("POST",url,destination(current)),200,key);
  } finally { h.close(); }
});

test("wrong admission state and missing synthetic legacy credentials retain recovery state",async()=>{
  for (const state of [{local:"unavailable"},{local:"uninitialized"},{local:"locked"}]) {
    const h = configured("empty",state);
    try {
      const before = await health(h);
      const route = state.local === "locked" ? routes[0] : routes[1];
      assert.equal(check(await h.call("POST",route+"?scenario=empty",destination(before)),409,"POST "+route).code,"library_conflict");
      if (state.local === "locked")
        assert.equal(check(await h.call("POST",routes[1]+"?scenario=empty",destination(before)),409,"POST "+routes[1]).code,"migration_incomplete");
      assert.deepEqual(await health(h),before);
    } finally { h.close(); }
  }
});
