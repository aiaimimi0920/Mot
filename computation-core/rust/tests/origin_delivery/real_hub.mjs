// Fixture Core/player + a response-loss relay. Neither executes nor settles game steps.
import assert from 'node:assert/strict';
import {spawn,execFileSync} from 'node:child_process';
import {createHash,randomUUID} from 'node:crypto';
import {createServer} from 'node:http';
import {mkdir,mkdtemp,cp,readFile,writeFile,stat,rename} from 'node:fs/promises';
import {join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {setTimeout as delay} from 'node:timers/promises';

const here=fileURLToPath(new URL('.',import.meta.url)), crate=resolve(here,'../..');
const work=await mkdtemp(join(crate,'target/real-origin-')), game=join(work,'game');
const godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe';
const demo='C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4/GodotDemo';
const commitRestart=process.argv[2]==='--commit-restart';
const hub=commitRestart?resolve(process.argv[3]):join(crate,'target/grant-check/intelligent-hub.exe'), sdk='addons/g2a_origin/g2a_origin_sdk.gd';
const hash=async p=>createHash('sha256').update(await readFile(p)).digest('hex');
const env={SystemRoot:process.env.SystemRoot,Path:process.env.Path};
for(const k of ['HOME','USERPROFILE','APPDATA','LOCALAPPDATA','TEMP','TMP'])env[k]=work;
async function until(f,ms,label){const end=Date.now()+ms;do{const v=await f();if(v)return v;await delay(35);}while(Date.now()<end);throw Error(`timeout: ${label}`);}
function child(exe,args,extra={},cwd=work){
  const p=spawn(exe,args,{env:{...env,...extra},cwd,stdio:['ignore','pipe','pipe'],windowsHide:true});
  const c={p,out:'',err:''};p.stdout.on('data',v=>c.out+=v);p.stderr.on('data',v=>c.err+=v);
  c.done=new Promise((ok,no)=>{p.once('close',(code,signal)=>ok({code,signal}));p.once('error',no);});return c;
}
async function reap(c,ms){if(!c)return;const t=setTimeout(()=>c.p.kill(),ms);try{return await c.done;}finally{clearTimeout(t);}}
function local(url){const u=new URL(url);assert.equal(u.protocol,'http:');assert.equal(u.hostname,'127.0.0.1');assert(+u.port>0);return u;}
async function request(url,token,options={}){
  return fetch(local(url),{...options,redirect:'error',headers:{Authorization:`Bearer ${token}`,'Content-Type':'application/json',...options.headers},signal:AbortSignal.timeout(options.ms??4000)});
}
const receipt={hub_sha256:await hash(hub),source_sha256:await hash(join(demo,sdk)),cases:[]};
console.log(work);
await mkdir(game);await cp(join(demo,'addons'),join(game,'addons'),{recursive:true});
execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-Command','. $env:MOT_STAGER; Set-ChestOriginWorker $env:MOT_TEST_COPY'],{env:{...env,MOT_STAGER:resolve(here,'../chest_origin_worker.ps1'),MOT_TEST_COPY:game},windowsHide:true,timeout:10000});
receipt.loaded_sha256=await hash(join(game,sdk));
assert.equal(receipt.loaded_sha256,'3b4f135743aea091f6f3a3d733c24b8925ea56b5c28d9d3dbd9fdcaaf5e1ad86');
await cp(join(here,'ledger_driver.gd'),join(game,'driver.gd'));
await writeFile(join(game,'project.godot'),'config_version=5\n[application]\nconfig/name="Mot private receipt test"\n[rendering]\nrenderer/rendering_method="gl_compatibility"\n');
const imp=child(godot,['--headless','--path',game,'--editor','--import'],{G2A_HUB_RUNTIME_FILE:join(work,'unused.json')});
assert.equal((await reap(imp,45000)).code,0);

async function run(mode){
  const dir=join(work,mode);await mkdir(dir);
  const runtime=join(dir,'runtime.json'),ledger=join(dir,'ledger.json');
  const ot=randomUUID(),ct=randomUUID(),pt=randomUUID();
  const s={mode,wire:[],beats:0};receipt.cases.push(s);
  const launch=()=>child(hub,['-origin-addr','127.0.0.1:0','-core-addr','127.0.0.1:0','-consent-addr','127.0.0.1:0','-ledger',ledger,'-runtime-file',runtime,'-open-dashboard=false','-origin-token',ot,'-core-tokens',`${ct}=fixture-core`,'-consent-token',pt,'-print-ports-json'],{G2A_HUB_RUNTIME_FILE:runtime},dir);
  let h=launch(),m;
  let g,relay,timer,beatError,stopping=false,sid;
  const events=()=>g.out.split(/\r?\n/).filter(l=>l.startsWith('LAB ')).map(l=>JSON.parse(l.slice(4)));
  async function inventory(){
    await until(()=>h.out.includes('\n'),4000,'own Hub inventory');
    const inv=JSON.parse(h.out.trim());m=JSON.parse(await readFile(runtime,'utf8'));
    assert.equal(m.pid,h.p.pid);assert.equal(resolve(inv.runtime_file),resolve(runtime));assert.equal(m.g2a_version,'0.0.1');
    for(const k of ['core_url','dashboard_url']){local(m[k]);assert.equal(m[k],inv[k]);}
    assert.equal(local(m.origin_url).host,inv.origin_addr);
    return {hub_pid:m.pid,version:m.g2a_version,ports:[inv.origin_addr,inv.core_addr,inv.consent_addr]};
  }
  try{
    Object.assign(s,await inventory());
    async function core(op,payload,session=sid){
      const request_id=randomUUID(),body=JSON.stringify({g2a_version:'0.0.1',request_id,timestamp_ms:Date.now(),operation:op,session_id:session,payload,extensions:{}});
      const r=await request(m.core_url+'/g2a/v1/core',ct,{method:'POST',body,ms:15000});
      const v=await r.json();assert.equal(v.request_id,request_id);assert.equal(v.g2a_version,'0.0.1');
      if(session)assert.equal(v.session_id,session);
      if(commitRestart&&op.startsWith('queue.')){
        (s.http??=[]).push({op,pid:m.pid,status:r.status,acceptance:v.acceptance,session,queue_id:payload.queue_id,
          result:v.result?.queue_state??null,error:v.error?.code,message:v.error?.message});
      }
      if(!r.ok||v.acceptance!=='accepted'||v.error)throw Object.assign(Error(`${op}: ${v.error?.code} ${v.error?.message}`),{status:r.status,envelope:v});
      return v.result;
    }
    let dropped=false;
    relay=createServer(async(req,res)=>{
      try{
        if(req.method!=='POST'||req.url!=='/g2a/v1/origin'||req.headers.authorization!==`Bearer ${ot}`){res.writeHead(403).end();return;}
        let body='';for await(const b of req)body+=b;
        const e=JSON.parse(body);
        if(commitRestart&&e.operation==='origin.sync'&&e.payload.settled_executions?.length&&!s.blocked){
          // Gate the real settlement delta, never synthesize an Origin response.
          const [term]=e.payload.settled_executions;
          assert.equal(e.payload.mode,'delta');assert.equal(term.state,'succeeded');assert.deepEqual(term.effect_summary,{held:true});
          await until(()=>events().some(x=>x.event==='settle'&&x.calls===1&&x.id===term.execution_id),1500,'Godot completed original effect');
          await mkdir(ledger+'.tmp');s.blocked={execution_id:term.execution_id,at:Date.now()};
        }
        const r=await request(m.origin_url+req.url,ot,{method:'POST',body}),text=await r.text(),v=JSON.parse(text);
        const matched=v.request_id===e.request_id&&v.g2a_version==='0.0.1';
        assert(matched);const accepted=r.ok&&v.acceptance==='accepted'&&!v.error;
        if(e.operation==='origin.sync'&&e.payload.settled_executions?.length){
          const row={rid:e.request_id,mode:e.payload.mode,rev:e.payload.rev,terminal:e.payload.settled_executions,accepted,status:r.status,error:v.error?.code,at:Date.now()};
          s.wire.push(row);
          if(mode==='lost-ack'&&accepted&&!dropped){dropped=true;row.withheld=true;res.destroy();return;}
        }
        res.writeHead(r.status,{'Content-Type':'application/json'}).end(text);
      }catch(err){if(commitRestart)s.relay_failure=err.message;res.destroy();}
    });
    await new Promise((ok,no)=>{relay.once('error',no);relay.listen(0,'127.0.0.1',ok);});
    g=child(godot,['--headless','--path',game,'--script','res://driver.gd'],{G2A_HUB_RUNTIME_FILE:runtime,MOT_FIXTURE_ORIGIN:`http://127.0.0.1:${relay.address().port}`,MOT_FIXTURE_TOKEN:ot,MOT_STOP_FILE:join(dir,'stop'),MOT_HOLD_OPEN:mode==='restart-running'?'1':'0'});
    s.game_pid=g.p.pid;
    await until(()=>events().some(x=>x.event==='ready'),5500,'Godot baseline + presence');
    const ui=m.dashboard_url,csrf=(await (await request(ui,pt)).text()).match(/const CSRF = "([a-f0-9]{32})"/)[1];
    const scope={allow_chat:false,permitted_methods:{'#01':['companion']}};
    const authorization=core('session.authorize',{slot_id:'slot-receipt-lab',requested_scope:scope});authorization.catch(()=>{});
    const prompt=await until(async()=>{const r=await request(ui+'trusted/pending',pt);const a=(await r.json()).scope_prompts;return a?.length===1&&a[0];},4000,'scope consent');
    const decision=await request(ui+'trusted/decide-scope',pt,{method:'POST',headers:{'X-G2A-CSRF':csrf},body:JSON.stringify({prompt_id:prompt.prompt_id,approved:true,remember_auto_join:false})});assert((await decision.json()).ok);
    const auth=await authorization;sid=auth.session_id;assert.deepEqual(auth.frozen_scope.permitted_methods,scope.permitted_methods);
    const beat=async()=>{const b=await core('session.heartbeat',{});assert(b.ready&&b.state==='active'&&b.scope_digest===auth.scope_digest);s.beats++;};
    await beat();timer=setInterval(()=>beat().catch(e=>{if(!stopping)beatError=e;}),350);
    const ctx=await core('context.pull',{}),qid=randomUUID();s.queue_id=qid;
    const start=Date.now();const submission=core('queue.submit',{queue_id:qid,epoch:ctx.epoch,based_on_rev:ctx.rev,trigger:'proactive',supersedes:false,intent_summary:'Synthetic companion holds a test marker',steps:[{step_index:0,method_id:'#01',actor:'companion',args:{}}]});
    submission.catch(()=>{}); // The original request may lose its transport when we terminate our Hub.
    const query=()=>core('queue.query',{queue_id:qid});
    async function disk(){
      const bytes=await readFile(ledger),d=JSON.parse(bytes),r=d.queues[`${sid}|${qid}`];
      if(!r)return null;
      assert.equal(r.session_id,sid);assert.equal(r.queue_id,qid);
      return {sha256:createHash('sha256').update(bytes).digest('hex'),state:r.state,execution:r.current_execution_id,steps:r.step_receipts,session:d.sessions[sid].state};
    }
    async function restart(running){
      s.session_id=sid;
      s.before=await until(async()=>{
        const d=await disk(),inv=events().find(x=>x.event==='invoke');
        return inv&&d?.state===(running?'running':'completed')&&(!running||d.execution===inv.id)&&d;
      },4500,'original persisted queue and Godot invocation');
      if(!running)assert.deepEqual(s.before.steps,s.final);
      stopping=true;clearInterval(timer);assert(!beatError);
      assert.equal(h.p.pid,s.hub_pid);assert(h.p.kill());s.interrupted_exit=await reap(h,2000);
      s.stopped=await disk();assert.equal(s.stopped.state,s.before.state);
      if(mode==='restart-commit-blocked'){
        assert((await stat(ledger+'.tmp')).isDirectory());assert.deepEqual(s.stopped,s.blocked_disk);
        await rename(ledger+'.tmp',ledger+'.released');s.unblocked_after_exit=true;
      }
      h=launch();s.restarted=await inventory();assert.notEqual(s.restarted.hub_pid,s.hub_pid);
      const state=running?'aborted':'completed';
      s.after=await disk();
      const q=await query();s.original_query=q;
      assert.equal(q.queue_id,qid);assert.equal(q.queue_state,state);
      assert.equal(s.after.state,state);assert.deepEqual(q.step_receipts,s.after.steps);assert.equal(q.step_receipts.length,1);
      if(running){
        assert.equal(q.step_receipts[0].state,'aborted');assert.equal(q.step_receipts[0].failure_reason,'hub_restarted_mid_execution');
      }else assert.deepEqual(q.step_receipts,s.final);
      await delay(700);assert.deepEqual((await query()).step_receipts,q.step_receipts);
    }
    if(commitRestart){
      const unknown=e=>{
        assert.equal(e.status,504);const v=e.envelope;
        assert.equal(v.acceptance,'unknown');assert.equal(v.result,null);assert.equal(v.error.code,'outcome_unknown');
        assert(v.error.message.includes(`"${qid}"`));return true;
      };
      await assert.rejects(submission,unknown);clearInterval(timer);
      await until(()=>events().some(x=>x.event==='settlement_ack'&&x.calls===1&&x.id===s.blocked.execution_id),2500,'Godot settlement ack');
      assert.equal(s.wire.length,1);assert(s.wire[0].accepted);assert(!s.relay_failure);
      await assert.rejects(query(),unknown);
      s.blocked_disk=await disk();assert.equal(s.blocked_disk.state,'running');
      assert.equal(s.blocked_disk.execution,s.blocked.execution_id);
      assert.deepEqual(s.blocked_disk.steps.map(x=>x.state),['executing']);
      if(mode==='restart-commit-repaired'){
        await rename(ledger+'.tmp',ledger+'.released');
        const q=await query();assert.equal(q.queue_id,qid);assert.equal(q.queue_state,'completed');
        s.final=q.step_receipts;assert.deepEqual(s.final,[{step_index:0,method_id:'#01',actor:'companion',state:'succeeded',effect_summary:{held:true}}]);
      }
      await restart(mode==='restart-commit-blocked');return;
    }
    if(mode==='restart-running'){
      await restart(true);
      s.submit_outcome=await submission.then(v=>{assert.equal(v.queue_id,qid);return 'returned';},e=>e.message);
      return;
    }
    assert.equal((await submission).queue_id,qid);
    const first=await until(async()=>{const q=await query();assert.equal(q.queue_id,qid);return q.queue_state==='completed'&&q;},4000,'first terminal');
    await until(()=>events().some(e=>e.event==='settlement_ack'),5500,'Origin receives terminal acknowledgement');
    const final=await query();s.elapsed_ms=Date.now()-start;s.events=events();s.final=final.step_receipts;
    assert.equal(final.queue_id,qid);assert.equal(final.queue_state,'completed');assert.deepEqual(first.step_receipts,s.final);
    assert.equal(s.final.length,1);const [row]=s.final;
    assert.equal(row.state,'succeeded');assert.equal(row.actor,'companion');assert.equal(row.method_id,'#01');assert.equal(row.step_index,0);assert.deepEqual(row.effect_summary,{held:true});
    const ids=s.events.filter(e=>['invoke','settle','settlement_ack'].includes(e.event));
    assert.deepEqual(ids.map(e=>e.event),['invoke','settle','settlement_ack']);assert(ids.every(e=>e.calls===1&&e.id===ids[0].id));
    assert(s.wire.every(w=>w.terminal.length===1&&w.terminal[0].execution_id===ids[0].id&&w.terminal[0].state==='succeeded'));
    if(row.execution_id!==undefined)assert.equal(row.execution_id,ids[0].id);
    if(mode==='lost-ack'){
      assert.deepEqual(s.wire.map(w=>[w.mode,w.accepted,w.error??null]),[
        ['delta',true,null],['delta',false,'stale_context'],['full',true,null]]);
      assert(s.wire[0].withheld);assert.equal(s.wire[1].rid,s.wire[0].rid);
      assert.deepEqual(s.events.filter(e=>e.event==='failed').map(e=>e.status),[0,409]);
    }else assert.equal(s.wire.length,1);
    assert(s.wire.at(-1).accepted);assert(s.elapsed_ms<30000&&s.beats>=2);assert(!beatError);assert((await stat(ledger)).size>0);
    if(mode==='restart-completed'){await restart(false);return;}
    stopping=true;clearInterval(timer);await core('session.close',{});s.passed=true;
  }finally{
    stopping=true;clearInterval(timer);
    if(g){await writeFile(join(dir,'stop'),'');s.game_exit=await reap(g,2000);s.events=events();}
    if(relay){relay.closeAllConnections();await new Promise(ok=>relay.close(ok));}
    h.p.kill();s.hub_exit=await reap(h,2000);
  }
}
for(const mode of commitRestart?['restart-commit-blocked','restart-commit-repaired']:process.argv.includes('--restart')?['restart-completed','restart-running']:['healthy','lost-ack']){
  try{
    await run(mode);const c=receipt.cases.at(-1);assert.equal(c.game_exit.code,0);
    if(mode.startsWith('restart-')){
      const invokes=c.events.filter(e=>e.event==='invoke');assert.equal(invokes.length,1);
      assert.deepEqual(c.events.at(-1),{event:'final_count',calls:1,id:invokes[0].id});
      if(mode==='restart-running'){assert.equal(c.wire.length,0);assert(!c.events.some(e=>e.event==='settle'));}
      c.passed=true;
    }
  }
  catch(e){receipt.cases.at(-1).failure=e.message;process.exitCode=1;}
  await writeFile(join(work,'receipt.json'),JSON.stringify(receipt,null,2));console.log(mode,receipt.cases.at(-1).failure??'passed');
}
