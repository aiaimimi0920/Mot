// Synthetic Origin in Node (not a browser). Normal SDK -> dedicated Hub -> candidate.
import { WebOriginSDK } from "../../../interaction-origin/typescript/web_demo/g2a_web_origin.js";
import { spawn } from "node:child_process";
import { randomUUID, createHash } from "node:crypto";
import { createInterface } from "node:readline";
import { createConnection } from "node:net";
import { once } from "node:events";
import { setTimeout as delay } from "node:timers/promises";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const target=fileURLToPath(new URL("../target/",import.meta.url));
const dir=fs.mkdtempSync(path.join(target,"workshop-http-"));
const hubExe=path.resolve(process.argv[2]), exe=path.join(target,"debug/mot-companiond.exe");
const sha=f=>createHash("sha256").update(fs.readFileSync(f)).digest("hex");
const slot="slot-web-hybrid", ot=randomUUID(), ct=randomUUID(), pt=randomUUID(), key=randomUUID();
const receipt={source:"synthetic Node WebOriginSDK over HTTP; real Hub and Rust; no browser",slot,
    hub_sha256:sha(hubExe),candidate_sha256:sha(exe),observations:[],effects:0};
const env={SystemRoot:process.env.SystemRoot,WINDIR:process.env.WINDIR,Path:process.env.Path,
    HOME:dir,TEMP:dir,TMP:dir,USERPROFILE:dir,APPDATA:dir,LOCALAPPDATA:dir};
const children=[];
function start(name,file,args,extra={}){
    const p=spawn(file,args,{cwd:dir,env:{...env,...extra},windowsHide:true,stdio:["pipe","pipe","ignore"]});
    children.push(p);p.on("exit",code=>receipt[name+"_exit"]=code);return p;
}
function bounded(p){return Promise.race([p,new Promise((_,reject)=>setTimeout(()=>reject(Error("timeout")),8000).unref())]);}
function line(stream){return bounded(once(createInterface({input:stream}),"line")).then(x=>x[0]);}
let hub,agent,sdk,port;
async function controlReply(op){
    if(!["observe","stop"].includes(op))throw Error("unexpected operation");
    const sock=createConnection(port,"127.0.0.1");try{
        const result=line(sock);sock.write(JSON.stringify({op,token:key})+"\n");
        return JSON.parse(await result);
    }finally{sock.destroy();}
}
async function control(op){
    const r=await controlReply(op);if(!r.ok)throw Error("control "+r.error);return r.result;
}
try{
    hub=start("hub",hubExe,["-desktop=false","-no-runtime-file","-stdin-control","-print-ports-json",
        "-origin-addr","127.0.0.1:0","-core-addr","127.0.0.1:0","-consent-addr","127.0.0.1:0",
        "-origin-token",ot,"-core-tokens",ct+"=fixture-core","-consent-token",pt]);
    const m=JSON.parse(await line(hub.stdout)), origin="http://"+m.origin_addr,dash=new URL(m.dashboard_url).origin;
    for(const u of [origin,m.core_url,dash])if(new URL(u).hostname!=="127.0.0.1")throw Error("not loopback");
    sdk=new WebOriginSDK({slotId:slot,hubOriginBaseUrl:origin,originToken:ot});
    sdk.registerCapability({method_id:"#01",name:"move_to",description:"Navigate companion to a visible scene prop",
        permitted_actors:["companion"],sustained:true,params_schema:{type:"object",required:["target_id"],properties:{target_id:{type:"string"}}}},
        ()=>{receipt.effects++;throw Error("unexpected execute")});
    let halted=false,opened=false;
    sdk.bindStateModule("spatial",()=>({companion_pos:[260,340],visible_props:[{id:"chest_right",opened}]}),()=>[]);
    sdk.bindStateModule("workshop",()=>({gold:120,timber:halted?0:15,line_A_status:halted?"halted_no_material":"running"}),()=>[]);
    await sdk.connect();
    const opts={redirect:"error",signal:AbortSignal.timeout(8000)};
    const html=await (await fetch(dash+"/",{...opts,headers:{Authorization:"Bearer "+pt}})).text();
    const csrf=html.match(/const CSRF = "([a-f0-9]{32})"/)?.[1];if(!csrf)throw Error("no player");
    const headers={"X-G2A-CSRF":csrf};
    agent=start("agent",exe,["start"],{MOT_SLOT:slot,MOT_CORE_ADDR:new URL(m.core_url).host,MOT_CORE_TOKEN:ct,MOT_LISTEN:"127.0.0.1:0",MOT_COMPANION_TOKEN:key});
    const ready=line(agent.stdout);ready.catch(()=>{});
    let p;
    for(let i=0;i<60&&!p&&agent.exitCode===null;i++){
        const a=(await (await fetch(dash+"/trusted/pending",{...opts,headers})).json()).scope_prompts??[];
        if(a.length>1)throw Error("unexpected prompts");p=a[0];if(!p)await delay(80);
    }
    if(!p||p.scope.slot_id!==slot||p.scope.allow_chat||p.scope.allow_visual||p.scope.allow_audio||Object.keys(p.scope.permitted_methods??{}).length)throw Error("scope not read-only");
    const decision=await fetch(dash+"/trusted/decide-scope",{...opts,method:"POST",headers:{...headers,"Content-Type":"application/json"},body:JSON.stringify({prompt_id:p.prompt_id,approved:true,remember_auto_join:false})});
    if(!(await decision.json()).ok)throw Error("not approved");
    receipt.scope_prompt=p.prompt_id;
    const addr=(await ready).match(/^READY 127\.0\.0\.1:(\d+)$/);if(!addr)throw Error("no listener");port=Number(addr[1]);
    for(const expected of ["running","halted_no_material"]){
        if(expected!=="running"){halted=true;await sdk.flushDirtySync(true);}
        const o=await control("observe");
        if(o.status!==expected||o.epoch!==1||o.rev!==receipt.observations.length+1||o.public.timber!==(halted?0:15)||!o.local_note||
            o.chat_delivered!==false||o.suggestion!==null||o.mode!=="read_only")throw Error("observation mismatch");
        receipt.observations.push({epoch:o.epoch,rev:o.rev,status:o.status,timber:o.public.timber,local_note:o.local_note});
    }
    if(process.argv[3]==="--revoke"){
        const status=async()=> (await fetch(dash+"/trusted/status",{...opts,headers})).json();
        const active=s=>(s.sessions??[]).filter(x=>x.slot_id===slot&&x.state==="active");
        const sessions=active(await status());
        if(sessions.length!==1||!sessions[0].session_id)throw Error("expected one authorized session");
        const revoked=await fetch(dash+"/trusted/revoke-session",{...opts,method:"POST",headers:{...headers,"Content-Type":"application/json"},body:JSON.stringify({session_id:sessions[0].session_id})});
        if(!revoked.ok||!(await revoked.json()).ok)throw Error("revocation not accepted");
        // Synthetic Origin continues normally after the Core loses its read grant.
        halted=false;opened=true;
        if(!await sdk.flushDirtySync(true))throw Error("new state was not published");
        const s=await status(), board=s.slots.find(x=>x.slot_id===slot);
        if(active(s).length||board?.epoch!==1||board.rev!==3)throw Error("missing post-revocation Hub state");
        const reply=await controlReply("observe");
        if(reply.ok!==false||!["permission_denied","revoked","not_connected"].includes(reply.error)||Object.keys(reply).sort().join(",")!=="error,ok")throw Error("expected error-only observation: "+(/^[a-z_]{1,40}$/.test(reply.error)?reply.error:"unexpected shape"));
        receipt.post_revoke={hub_epoch:board.epoch,hub_rev:board.rev,active_sessions:0,observe_error:reply.error,result_returned:false};
    }
    await control("stop"); if(agent.exitCode===null)await bounded(once(agent,"exit"));
}catch(e){process.exitCode=1;console.error("fixture:",e.message.replace(/[a-f0-9-]{32,}/gi,"[redacted]"));}
finally{
    sdk?.close();
    if(hub && hub.exitCode===null){hub.stdin.end("\nstop\n");try{await bounded(once(hub,"exit"));}catch{}}
    for(const p of children)if(p.exitCode===null&&!p.signalCode){p.kill();await bounded(once(p,"exit"));}
    receipt.memory_files=fs.readdirSync(dir).filter(n=>n.includes("sqlite")).length;
    if(receipt.memory_files||receipt.effects||receipt.hub_exit!==0||receipt.agent_exit!==0)process.exitCode=1;
    receipt.runner_exit=process.exitCode??0;
    fs.writeFileSync(path.join(dir,"receipt.json"),JSON.stringify(receipt,null,2));console.log(dir,JSON.stringify(receipt));
}
