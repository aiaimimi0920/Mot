// Real release addon and HTTPRequest; a synthetic receiver, not an actual Hub.
import { spawn, execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { cp, mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const here = fileURLToPath(new URL('.', import.meta.url));
const crate = resolve(here, '../..');
const release = 'C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4/GodotDemo';
const godot = 'C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe';
const work = await mkdtemp(join(crate,'target/origin-godot-'));
const game = join(work,'game');
await mkdir(game);
await cp(join(release,'addons'),join(game,'addons'),{recursive:true});
const sdk = 'addons/g2a_origin/g2a_origin_sdk.gd';
const hash = async p => createHash('sha256').update(await readFile(p)).digest('hex');
const source = await hash(join(release,sdk));
assert.equal(await hash(join(game,sdk)),source);
assert.equal(source,'a6742a67e944b9f1d88a3ea27cd6310e1998e86fb8ac84486e55968b0223fa08');
// Use exactly the player's staging helper, not a second patch in the fixture.
if(!process.argv.includes('--original')){
  execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-Command',
    '. $env:MOT_STAGER; Set-ChestOriginWorker $env:MOT_TEST_COPY'],
    {env:{...process.env,MOT_STAGER:resolve(here,'../chest_origin_worker.ps1'),MOT_TEST_COPY:game},windowsHide:true,timeout:10000});
}
await cp(join(here,'driver.gd'),join(game,'driver.gd'));
await writeFile(join(game,'project.godot'),'config_version=5\n[application]\nconfig/name="Mot Origin delivery fixture"\n[rendering]\nrenderer/rendering_method="gl_compatibility"\n');
const env = {SystemRoot:process.env.SystemRoot, Path:process.env.Path};
for (const k of ['HOME','USERPROFILE','APPDATA','LOCALAPPDATA','TEMP','TMP']) env[k]=work;
async function engine(name,args,extra={},limit=22000) {
  const child=spawn(godot,['--headless','--path',game,...args],{env:{...env,...extra},cwd:work,windowsHide:true,stdio:['ignore','pipe','pipe']});
  let log='',timedOut=false;
  for(const s of [child.stdout,child.stderr]) s.on('data',d=>log+=d.toString());
  const timer=setTimeout(()=>{timedOut=true;child.kill();},limit);
  let code;
  try { code=await new Promise((ok,no)=>{child.once('error',no);child.once('close',ok);}); }
  finally {clearTimeout(timer);await writeFile(join(work,name+'.log'),log);}
  return {code,timedOut,log,pid:child.pid};
}
const receipt={source:join(release,sdk),source_sha256:source,loaded_sha256:await hash(join(game,sdk)),work,cases:[]};
console.log(work);
const imported=await engine('import',['--editor','--import'],{},45000);
assert.equal(imported.code,0,imported.log);
for(const mode of ['healthy','conflict','start','silent']) {
  const rows=[]; let rev=0, step=0;
  const server=createServer(async(req,res)=>{
    let data='';for await(const chunk of req)data+=chunk;
    const e=JSON.parse(data), p=e.payload;
    let status=200;
    const before=rev;
    if(e.operation==='origin.sync'){
      const {tick}=p.state_brief.lab;
      if(mode==='conflict' && tick>0 && step<2) status=[409,503][step++];
      else if(mode==='silent' && tick===1 && step++===0) status=0;
      else if(p.mode==='delta' && p.base_rev!==rev) status=409;
      if(status===200)rev=p.rev;
      rows.push({mode:p.mode,rev:p.rev,base:p.base_rev,tick,terminal:p.settled_executions,
        before,after:rev,status,request:e.request_id});
    }
    if(!status)return; // deliberately no response; no settlement accepted
    res.writeHead(status,{'Content-Type':'application/json'});
    res.end(JSON.stringify({g2a_version:'0.0.1',request_id:e.request_id,
      acceptance:status===200?'accepted':'rejected',error:status===200?null:{code:'fixture'}}));
  });
  const item={mode,rows};receipt.cases.push(item);
  try {
    await new Promise((ok,no)=>{server.once('error',no);server.listen(0,'127.0.0.1',ok);});
    const t=Date.now();
    const r=await engine(mode,['--script','res://driver.gd'],{MOT_CASE:mode,MOT_LOOPBACK:`http://127.0.0.1:${server.address().port}`});
    Object.assign(item,{code:r.code,timedOut:r.timedOut,pid:r.pid,elapsed_ms:Date.now()-t});
    assert.equal(r.code,0,`engine exit ${r.code}; see ${mode}.log`);
    const report=JSON.parse(r.log.match(/^DELIVERY (.+)$/m)[1]);item.driver=report;
    const accepted=rows.filter(x=>x.status===200);
    assert.deepEqual(accepted.flatMap(x=>x.terminal),[{execution_id:'synthetic-hold',state:'succeeded',effect_summary:{held:true}}]);
    assert.equal(report.calls,1);assert.deepEqual(report.cached,accepted.flatMap(x=>x.terminal)[0]);
    assert.deepEqual(report.acks,accepted.map(x=>x.rev));
    assert.deepEqual(accepted.slice(-2).map(x=>x.tick),[2,3]);
    assert.equal(accepted.at(-1).base,accepted.at(-2).rev);
    const failed=report.failures;
    assert(failed.every(x=>x.ack===1 && x.op==='origin.sync'));
    assert(rows.filter(x=>x.status!==200).every(x=>x.before===1 && x.after===1));
    if(mode==='conflict'){
      assert.deepEqual(rows.slice(1,4).map(x=>[x.mode,x.status]),[['delta',409],['full',503],['full',200]]);
      assert.equal(rows[2].request,rows[3].request);
      assert.deepEqual(failed.map(x=>x.code),[409,503]);
    }else if(mode==='start'){
      assert.equal(failed.length,1);assert.equal(failed[0].code,0);assert.notEqual(failed[0].result,0);
      assert.equal(failed[0].tick,1); // synchronous, before queueing tick 2
      assert.deepEqual(rows.map(x=>x.tick),[0,1,2,3]);
    }else if(mode==='silent'){
      assert.equal(failed.length,1);assert.equal(failed[0].result,13); // HTTPRequest.RESULT_TIMEOUT
      assert.equal(rows[1].request,rows[2].request);
    }else assert.equal(failed.length,0);
    item.passed=true;
  }catch(e){item.error=e.message; process.exitCode=1;}
  finally {server.closeAllConnections();await new Promise(ok=>server.close(ok));}
  console.log(mode,item.passed??item.error,item.elapsed_ms);
}
await writeFile(join(work,'receipt.json'),JSON.stringify(receipt,null,2));
