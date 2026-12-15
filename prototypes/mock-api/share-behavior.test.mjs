import assert from "node:assert/strict";
import test from "node:test";
import "./fixture.js";
import {extendFixture} from "./fixture-business.mjs";

const failure = status => e => e.problem?.status === status;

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
  const encoded = "1MEMSHARE1:" + gzipSync(Buffer.from(JSON.stringify({v:1,kind:"subtree",root_title:"Tree",items:[
    {id:"r1",kind:"context",title:"Root",content:"root body"},{id:"c1",kind:"context",title:"Child",content:"child body",parent_id:"r1"},
    {id:"s1",kind:"context",title:"Empty",content:"   "},{id:"o1",kind:"context",title:"Orphan",content:"orphan body",parent_id:"s1"}
  ]}))).toString("base64");
  const wrapped = `-----BEGIN respire SHARE-----\n${encoded}\n-----END respire SHARE-----`;
  assert.equal(f.request("POST","/v1/memories/share/preview",{payload:wrapped}).data.count,4);
  const treeRes = f.request("POST","/v1/memories/share/import",{payload:wrapped,parent:"note-1",force:true}).data;
  assert.equal(treeRes.imported,3); assert.equal(treeRes.skipped,1); assert.equal(treeRes.reattached,1); assert.equal(treeRes.orphaned,1);
  const stored = f.request("GET","/v1/memories").data.items;
  const importedRoot = stored.find(m => m.title === "Root");
  assert.equal(importedRoot.parent_id,"note-1");
  assert.equal(stored.find(m => m.title === "Child").parent_id,importedRoot.id);
  assert.equal(stored.find(m => m.title === "Orphan").parent_id,"note-1");
  const reExport = f.request("GET",`/v1/memories/share?root=${importedRoot.id}`).data;
  assert.equal(reExport.count,2);
  const reImported = f.request("POST","/v1/memories/share/import",{payload:reExport.payload,parent:"note-2",force:true}).data;
  assert.equal(reImported.imported,2); assert.equal(reImported.reattached,1);
  const afterReImport = f.request("GET","/v1/memories").data.items;
  const reRoot = afterReImport.find(m => m.parent_id === "note-2" && m.title === "Root");
  assert.ok(reRoot && afterReImport.find(m => m.parent_id === reRoot.id && m.title === "Child"));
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
  assert.equal(JSON.parse(f.request("GET",`/v1/memories/share?root=${decItem.id}`).data.payload).items[0].kind,"decision");
});
