import assert from "node:assert/strict";
import {createHash, randomUUID} from "node:crypto";
import {createServer} from "node:http";
import {cp, mkdir, mkdtemp, readFile, realpath, rm, writeFile} from "node:fs/promises";
import {dirname, join, resolve} from "node:path";
import {setTimeout as delay} from "node:timers/promises";
import {isolatedEnv, loopbackPort, ownedProcess} from "../../targets.mjs";

// Delivers scripted ciphertext and records requests. Both clients execute their
// real sync/materialization/edit paths; this fixture implements no merge rules.
const [binary, inputPath, outputPath] = process.argv.slice(2);
const input = JSON.parse(await readFile(inputPath,"utf8"));
const digest = createHash("sha256").update(await readFile(binary)).digest("hex");
assert.equal(digest,"ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a");
const vectors = JSON.parse(await readFile(new URL("vault-v1-v4.json",import.meta.url),"utf8")).vectors;
const vector = vectors.find(v=>v.version===4 && v.domain===(input.legacy?"onememory":"rsrs"));
const scratch = await realpath(dirname(inputPath));
const root = await mkdtemp(join(scratch,"released-old-"));
const requests = [], uploaded = [];
const cloud = createServer(async (req,res)=>{
  try {
    const url = new URL(req.url,"http://localhost");
    let text="";
    for await (const chunk of req) text+=chunk;
    for (const marker of [input.entry.content,input.entry.title,input.entry.project]) {
      assert(!text.includes(marker),"plaintext business marker escaped to cloud");
    }
    requests.push({method:req.method,path:url.pathname,body:text});
    const json = (value,status=200)=>{res.writeHead(status,{"content-type":"application/json"});res.end(JSON.stringify(value));};
    if(url.pathname==="/sync/capabilities") return json(input.v2?{
      protocols:[2],epoch:"e",push_items:100,push_bytes:1048576,conflict_resolution:false
    }:{},input.v2?200:404);
    const incoming=[input.parent_blob,input.blob];
    if(url.pathname==="/pull") return json({blobs:incoming,cursor:2,total:2,alive:2});
    if(["/v2/snapshot","/v2/pull"].includes(url.pathname)) return json({epoch:"e",until:2,cursor:2,
      has_more:false,total:2,alive:2,changes:incoming.map((blob,i)=>({rev:i+1,status:"applied",op_id:null,blob}))
        .filter(c=>c.rev>Number(url.searchParams.get("after")??0))});
    if(url.pathname==="/push/batch") {
      const items=JSON.parse(text).items;
      uploaded.push(...items.map(blob=>({...blob,user:"owner"})));
      return json({replaced:items.map(()=>true)});
    }
    if(url.pathname==="/v2/push/batch") {
      const items=JSON.parse(text).items;
      uploaded.push(...items.map(op=>op.blob));
      return json({results:items.map(op=>({op_id:op.op_id,status:"applied",stored_rev:3,head_rev:3}))});
    }
    throw new Error("Unexpected cloud request "+req.method+" "+url.pathname);
  } catch(error) {res.writeHead(500);res.end(String(error));}
});
let runner;
try {
  await new Promise(resolve=>cloud.listen(0,"127.0.0.1",resolve));
  const port=await loopbackPort(),token=randomUUID(),env=isolatedEnv(root,port,token);
  Object.assign(env,{RSRS_SUPER:vector.unlock_factor,RSRS_NO_AUTOSYNC:"1",RSRS_CORE_TEST_MODE:"1"});
  await mkdir(join(env.RSRS_DATA_DIR,"runtime"),{recursive:true});
  await cp(new URL("../db/respire-1x-synthetic.db",import.meta.url),join(env.RSRS_DATA_DIR,"rsrs.db"));
  await writeFile(join(env.RSRS_DATA_DIR,"session.json"),JSON.stringify({user:"owner",
    addr:"http://127.0.0.1:"+cloud.address().port,token:"synthetic-cloud-token",vault_version:4,
    kdf_salt:vector.kdf_salt,urk_nonce:vector.urk_nonce,wrapped_urk:vector.wrapped_urk}),{flag:"wx"});
  await writeFile(join(env.RSRS_DATA_DIR,"runtime/token"),token,{flag:"wx"});
  runner=ownedProcess(binary,["serve","--host","127.0.0.1","--port",String(port),"--data-dir",env.RSRS_DATA_DIR],
    {cwd:dirname(binary),env,stdio:["ignore","ignore","pipe"]});
  let diagnostics="";
  runner.child.stderr.on("data",chunk=>{diagnostics=(diagnostics+chunk.toString()).slice(-4000);});
  const base="http://127.0.0.1:"+port;
  let health;
  for(let i=0;i<200;i++) {
    runner.assertRunning();
    try {health=await fetch(base+"/api/health",{signal:AbortSignal.timeout(500)}).then(r=>r.json());} catch{}
    if(health?.startup_complete && health.state==="ready") break;
    await delay(100);
  }
  assert.equal(health?.state,"ready",diagnostics);
  assert.equal(health.pid,runner.child.pid);
  assert.equal(health.image_sha256,digest);
  assert.equal(await realpath(health.data_dir),await realpath(env.RSRS_DATA_DIR));
  const scope=Object.fromEntries(["account_id","instance_id","generation"].map(k=>[k,health[k]]));
  async function command(args) {
    const id=randomUUID();
    const response=await fetch(base+"/api/rpc",{method:"POST",headers:{authorization:"Bearer "+token,"content-type":"application/json"},
      body:JSON.stringify({v:1,id,operation_id:id,idempotency_key:id,scope,method:"cli.exec",args:["--json",...args]}),
      signal:AbortSignal.timeout(30000)});
    assert.equal(response.status,200);
    const result=await response.json();
    assert(result.ok,JSON.stringify(result));
    return result.envelope;
  }
  await command(["sync"]);
  const shown=await command(["show",input.entry.id]);
  assert.equal(shown.details.entry.content,input.entry.content);
  assert.equal(shown.details.entry.title,input.entry.title);
  assert.equal(shown.details.entry.project,input.entry.project);
  await command(["promote",input.entry.id]);
  await command(["sync"]);
  assert(uploaded.length>0,"old client did not send an encrypted edit");
  assert.notEqual(uploaded.at(-1).ciphertext,input.blob.ciphertext,"old relationship edit must reseal the payload");
  await writeFile(outputPath,JSON.stringify({blob:uploaded.at(-1),requests,binary_sha256:digest,
    runtime_version:health.runtime_version,old_show:shown.details.entry}));
  console.log("PASS released old client new-to-old read and old-to-new encrypted upload: V"+(input.v2?2:1)+" "+vector.domain);
} finally {
  if(runner) await runner.stop();
  await new Promise(resolve=>cloud.close(resolve));
  assert.equal(await realpath(root),resolve(root),"owned fixture root redirected");
  await rm(root,{recursive:true});
}
