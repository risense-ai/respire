import assert from 'node:assert/strict';
import {createCipheriv, createDecipheriv, createHash, hkdfSync, randomBytes} from 'node:crypto';
import {copyFileSync,mkdtempSync,mkdirSync,readFileSync,realpathSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {createServer} from 'node:net';
import {spawnSync} from 'node:child_process';
import {assertBinary, ownedProcess, withCleanup} from '../../targets.mjs';

const [tempPath,binary,sha,seed,mode,cli]=process.argv.slice(2);
assert(mode===undefined || mode==='--dev17' || mode==='--onememory');
const standalone=mode==='--onememory';
if(standalone) assert([
  '90a535a799fd19aa1016c2b0ad590ab57784027140ab7d891850477c6bdaddc4',
  '3041f924bfed5103cc0695a6621ff7400aec88aba05e74d0dd5c5402499b5d26',
  'c708bc5317cb1e29f4640550995b0656fb661439a1e554155a383a0fc849ac64',
].includes(sha));
const dev17=mode==='--dev17';
if(dev17) assert.equal(sha,'ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a');
assert.equal(process.platform,'win32','This fixture currently attests Windows only');
assert(tempPath && /^[a-f0-9]{64}$/.test(sha),'Supply an owned temp directory, Runtime binary, lowercase SHA-256 and synthetic seed executable');
await assertBinary(binary,'Runtime');
await assertBinary(seed,'synthetic Vault seed');
const temp=realpathSync(tempPath);
const base=new URL('../db/respire-1x-synthetic.db',import.meta.url);
const vectorPath=new URL('./vault-v1-v4.json',import.meta.url);
const digest=value=>createHash('sha256').update(value).digest('hex');
assert.equal(digest(readFileSync(binary)),sha);
if(cli){
  assert(dev17,'Only dev.17 accepts the paired dev.6 CLI');
  await assertBinary(cli,'dev.6 CLI');
  assert.equal(digest(readFileSync(cli)),'c3f340948683dcc8416468d742ba2d8a3279169730f79823c67093681860c146');
}
const vectorBytes=readFileSync(vectorPath);
assert.equal(digest(vectorBytes),'e7b82d4180c32960149f6a2ea1ca41f09e52b76d754f63bec6da7d242fec1e92');
const fixtures=JSON.parse(vectorBytes.toString('utf8'));
assert.equal(fixtures.synthetic,true);
assert.equal(fixtures.vectors.length,8);
assert.equal(digest(readFileSync(base)),'a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d');
const samePath=x=>realpathSync(x).toLowerCase().replace(/^..[?]./,'');
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const id='aaaaaaaa-0000-4000-8000-000000000001';
const user='card018-public-synthetic';
const at='2026-01-01T00:00:00.000Z';

async function run(v){
  const {version,domain}=v;
  assert([1,2,3,4].includes(version)&&['onememory','rsrs'].includes(domain));
  const root=realpathSync(mkdtempSync(join(temp,'vault-'+version+'-'+domain+'-')));
  return withCleanup(()=>exercise(v,root),async()=>{
    assert.equal(dirname(root),temp,'Refusing to clean outside the owned case root');
    assert.equal(realpathSync(root),root,'Owned case root was redirected');
    rmSync(root,{recursive:true});
  });
}

async function exercise(v,root){
  const {version,domain}=v;
  mkdirSync(join(root,'runtime'));
  const db=join(root,standalone?'onememory.db':'rsrs.db');
  copyFileSync(base,db);
  // Legacy readers resolve login before Vault selection, even for v2-v4.
  const factors={};
  if(standalone || dev17){
    factors.pass=version === 1 ? v.unlock_factor : 'synthetic-unused-login';
    if(version === 1) factors.secret=v.account_secret;
    if(version === 2 || version === 3) factors.super=v.unlock_factor;
    if(version === 3) factors.secret_key=v.secret_key;
  }
  const session=JSON.stringify({...factors,user,addr:'https://card018.invalid',vault_version:version,kdf_salt:v.kdf_salt,urk_nonce:v.urk_nonce,wrapped_urk:v.wrapped_urk});
  writeFileSync(join(root,'session.json'),session,{mode:0o600,flag:'wx'});
  const hostToken=randomBytes(32).toString('hex');
  writeFileSync(join(root,'runtime','token'),hostToken,{mode:0o600,flag:'wx'});
  const env={};
  for(const name of ['SystemRoot','WINDIR','PATH','PATHEXT','SYSTEMDRIVE']) if(process.env[name]) env[name]=process.env[name];
  Object.assign(env,{HOME:root,USERPROFILE:root,APPDATA:root,LOCALAPPDATA:root,TEMP:root,TMP:root,RSRS_DATA_DIR:root,RSRS_RPC_TOKEN:hostToken,RSRS_NO_AUTOSYNC:'1'});
  // Frozen ciphertext is a bare string, not a valid memory record. Verify its exact bytes
  // with the fixture's independently published data key, then seal a valid historical
  // memory object carrying that same exact text for the product read.
  const key=hkdfSync('sha256',Buffer.from(v.expected_urk_hex,'hex'),Buffer.alloc(0),Buffer.from(domain+':data:v1'),32);
  const frozen=Buffer.from(v.data.ciphertext.replace(/^rsrs:v1:/,''),'hex');
  const decipher=createDecipheriv('aes-256-gcm',key,Buffer.from(v.data.nonce_hex,'hex'));
  decipher.setAuthTag(frozen.subarray(-16));
  assert.equal(Buffer.concat([decipher.update(frozen.subarray(0,-16)),decipher.final()]).toString('utf8'),v.data.expected_utf8);
  function seedRow(id){
    const structured=JSON.stringify({kind:'knowledge',tags:'',title:'Golden Vault memory',content:v.data.expected_utf8,user,computer:'',project:'',created_at:at,updated_at:at});
    const nonce=randomBytes(12);
    const cipher=createCipheriv('aes-256-gcm',key,nonce);
    const marker=domain==='rsrs'?'rsrs:v1:':'';
    const ciphertext=marker+Buffer.concat([cipher.update(structured),cipher.final(),cipher.getAuthTag()]).toString('hex');
    const seeded=spawnSync(seed,[db],{env,input:JSON.stringify({id,user,ciphertext,nonce:nonce.toString('hex')}),encoding:'utf8',timeout:5000,windowsHide:true});
    if(seeded.status!==0)throw new Error('native SQL fixture seed failed: '+seeded.status+' '+seeded.stderr);
  }
  seedRow(id);
  const parent='bbbbbbbb-0000-4000-8000-000000000002';
  const moveCase=dev17 && version === 4 && domain==='rsrs';
  if(moveCase) seedRow(parent);
  const socket=createServer();
  await new Promise((resolve,reject)=>socket.listen(0,'127.0.0.1',resolve).once('error',reject));
  const port=socket.address().port;
  await new Promise(resolve=>socket.close(resolve));
  assert.notEqual(port,15169);
  env.RSRS_RPC_PORT=String(port);
  function directShow(exe,env){
    const result=spawnSync(exe,['--direct','--json','show',id],{cwd:root,env,encoding:'utf8',timeout:15000,windowsHide:true});
    assert.equal(result.status,0);
    const output=JSON.parse(result.stdout);
    assert.equal(output.command,'show');
    const entry=output.details.entry;
    assert.equal(entry.id,id);
    assert.equal(entry.content,v.data.expected_utf8);
  }
  if(standalone){
    directShow(binary,{...env,ONEMEMORY_RPC_PORT:String(port),ONEMEMORY_RPC_TOKEN:hostToken,
      ONEMEMORY_DATA_DIR:root,ONEMEMORY_NO_AUTOSYNC:'1'});
    console.log([version,domain,'NA,NA,NA,NA,direct-show-exact-utf8,NA'].join(','));
    return;
  }
  const endpoint='http://127.0.0.1:'+port;
  // The published dev.17 reader predates the HTTP unlock endpoint.
  if(dev17 && version === 4) env.RSRS_SUPER=v.unlock_factor;
  const runner=ownedProcess(binary,['serve','--host','127.0.0.1','--port',String(port),'--data-dir',root],{cwd:dirname(binary),env,stdio:['ignore','ignore','pipe']});
  const worker=runner.child;
  worker.stderr.resume();
  const request=(path,body)=>fetch(endpoint+path,{method:'POST',headers:{Authorization:'Bearer '+hostToken,'Content-Type':'application/json'},body:JSON.stringify(body),signal:AbortSignal.timeout(11000),redirect:'error'});
  const health=async()=>{
    const res=await fetch(endpoint+'/api/health',{signal:AbortSignal.timeout(900),redirect:'error'});
    assert.equal(res.status,200);
    const h=await res.json();
    assert.equal(h.pid,worker.pid);
    assert.equal(h.image_sha256,sha);
    assert.equal(samePath(h.image_path),samePath(binary));
    assert.equal(samePath(h.data_dir),samePath(root));
    // Bind the loopback response to the endpoint published in this test's
    // fresh, private profile before any synthetic unlock factors are sent.
    const published=JSON.parse(readFileSync(join(root,'runtime','endpoint.json'),'utf8'));
    assert.equal(published.pid,worker.pid);
    assert.equal(published.url,endpoint);
    assert.equal(published.image_sha256,sha);
    assert.equal(samePath(published.data_dir),samePath(root));
    assert.equal(published.instance_id,h.instance_id);
    return h;
  };
  try{
    const deadline=Date.now()+22000;
    let initial;
    while(Date.now()<deadline){
      runner.assertRunning();
      let current;
      try{current=await health();}catch(err){if(err.name==='AssertionError')throw err;await sleep(120);continue;}
      const ready=dev17 ? current.state==='ready' && current.store_ready :
        current.state==='locked' && current.credential_state==='required';
      if(current.startup_complete && ready){
        initial=current;break;
      }
      await sleep(120);
    }
    assert(initial,'never reached expected startup state');
    const scope=Object.fromEntries(['account_id','instance_id','generation'].map(k=>[k,initial[k]]));
    if(!dev17){
      const frame=good=>{
        const factor=good?v.unlock_factor:version===4?'A3-000000-000000-000000-000000-000000-000000':'wrong-public-fixture-factor';
        return {schema_version:2,profile:root,session_sha256:digest(session),instance_id:initial.instance_id,generation:initial.generation,
          super_password:version===1?null:factor,login_password:version===1?factor:null,
          legacy_secret:version===1?v.account_secret:version===3?v.secret_key:null,
          provider_update:{kind:'replace',credentials:[]}};
      };
      const negative=await request('/api/runtime/unlock',frame(false));
      assert.equal(negative.status,409,'wrong factor accepted or unexpected endpoint status');
      const still=await health();
      assert.equal(still.store_ready,false);
      assert.equal(still.instance_id,initial.instance_id);
      const positive=await request('/api/runtime/unlock',frame(true));
      if(positive.status!==200)throw Error('correct factor '+positive.status);
      const receipt=await positive.json();
      assert.equal(receipt.schema_version,2);
      assert.equal(receipt.store_ready,true);
      assert.equal(receipt.provider_status.state,'ready');
      const opened=await health();
      assert.equal(opened.store_ready,true);
      assert.equal(opened.instance_id,initial.instance_id);
    }
    const rpc=async (name,args)=>{
      const req={v:1,id:name,operation_id:name+'-operation',idempotency_key:name+'-key',
        scope,method:'cli.exec',args:['--json',...args]};
      const response=await request('/api/rpc',req);
      assert.equal(response.status,200);
      const result=await response.json();
      assert.equal(result.id,name);
      assert.equal(result.ok,true,name);
      assert.equal(result.envelope.command,args[0]);
      return result.envelope.details;
    };
    const {entry}=await rpc('card018-vault-show',['show',id]);
    assert.equal(entry.id,id);
    assert.equal(entry.content,v.data.expected_utf8);
    if(cli){
      directShow(cli,{...env,RSRS_CLIENT_ONLY:'1',RSRS_NO_AUTOSTART:'1',RSRS_RUNTIME_BIN:binary});
      assert.equal((await health()).instance_id,initial.instance_id);
    }
    if(moveCase){
      await rpc('legacy-attach',['attach',id,'--parent',parent]);
      const moved=await rpc('legacy-read-moved',['show',id]);
      assert.equal(moved.entry.id,id);
      assert.equal(moved.entry.parent_id,parent);
      assert.equal(moved.entry.content,v.data.expected_utf8);
    }
    const unlock=dev17 ? 'NA,NA,NA,ready' : '409,locked,200,ready';
    const retrieval=moveCase?'legacy-show-attach-show':'legacy-show-exact-utf8';
    console.log([version,domain,unlock,cli?'paired-direct+'+retrieval:retrieval,initial.capabilities.join('|')].join(','));
  }finally{
    await runner.stop();
  }
}
console.log('version,domain,wrong_factor,wrong_post_state,correct_factor,correct_post_state,retrieval,capabilities');
let failures=0;
for(const v of fixtures.vectors){
  if(standalone && v.domain!=='onememory') continue;
  // These CLIs consult the native store before ONEMEMORY_SUPER for v4.
  if(standalone && v.version === 4){
    console.log([v.version,v.domain,'NA,NA,NA,NA,UNTESTED-native-store-first,NA'].join(','));
    continue;
  }
  try{await run(v)}catch(err){failures++;console.error('FAIL',v.version,v.domain,err.message)}
}
if(failures)process.exitCode=1;
else if(standalone)process.exitCode=2;
