// One real Chrome launch, no fallback. Only static assets from the pinned demo.
import fs from "node:fs";
import path from "node:path";
import {createServer} from "node:http";
import {createConnection} from "node:net";
import {createRequire} from "node:module";
import {spawn} from "node:child_process";
import {randomUUID,createHash} from "node:crypto";
import {once} from "node:events";
import {createInterface} from "node:readline";
import {setTimeout as delay} from "node:timers/promises";
import {fileURLToPath} from "node:url";

const target=fileURLToPath(new URL("../target/",import.meta.url));
const demo=new URL("../../../interaction-origin/typescript/web_demo/",import.meta.url);
const dir=fs.mkdtempSync(path.join(target,"workshop-chrome-"));
const [pw,chrome,hubExe]=process.argv.slice(2);
const exe=path.join(target,"debug/mot-companiond.exe"),slot="slot-web-hybrid";
const sha=createHash("sha256").update(fs.readFileSync(exe)).digest("hex");
const r={stage:"preflight",candidate_sha256:sha,static_hits:0,chrome_launches:0};
const allowed=new Set(), children=[];
const env={SystemRoot:process.env.SystemRoot,WINDIR:process.env.WINDIR,Path:process.env.Path};
for(const k of ["TEMP","TMP","LOCALAPPDATA","APPDATA","HOME","USERPROFILE"])env[k]=dir;
// Playwright itself creates the temporary profile using the Node parent's tmpdir.
process.env.TMP=process.env.TEMP=dir;
const server=createServer((req,res)=>{
    const pathname=new URL(req.url,"http://127.0.0.1").pathname;
    res.setHeader("Referrer-Policy","no-referrer");
    if(pathname==="/probe"){r.static_hits++;res.setHeader("Content-Type","text/html");res.end('<p></p><script>document.querySelector("p").textContent="mot-ready"</script>');}
    else if(["/index.html","/g2a_web_origin.js"].includes(pathname)){
        res.setHeader("Content-Type",pathname.endsWith("js")?"text/javascript":"text/html; charset=utf-8");
        res.end(fs.readFileSync(new URL(pathname.slice(1),demo)));
    }else{res.writeHead(404);res.end();}
});
function check(ok,label){if(!ok)throw Error(label);}
const bounded=p=>Promise.race([p,delay(8000,null,{ref:false}).then(()=>{throw Error("fixture timeout")})]);
function line(s){return bounded(once(createInterface({input:s}),"line")).then(([x])=>x);}
function start(name,file,args,extra={}){
    const p=spawn(file,args,{cwd:dir,windowsHide:true,env:{...env,...extra},stdio:["pipe","pipe","ignore"]});
    children.push(p);p.on("exit",c=>r[name+"_exit"]=c);return p;
}
const [ot,ct,pt,key]=Array.from({length:4},()=>randomUUID());
let browser,hub,agent,port;
async function control(op){
    check(["observe","stop"].includes(op),"invalid control operation");
    const sock=createConnection(port,"127.0.0.1");
    try{const reply=line(sock);sock.write(JSON.stringify({op,token:key})+"\n");return JSON.parse(await reply);}
    finally{sock.destroy();}
}
try{
    check(sha==="f1b033e37f25ca81ea5a32b53dc51737741846f903d675a03c1385cd26b7cd2c","wrong candidate");
    server.listen(0,"127.0.0.1");await once(server,"listening");
    const site="http://127.0.0.1:"+server.address().port;allowed.add(site);
    const {chromium}=createRequire(import.meta.url)(pw);
    r.stage="chrome.launch";r.chrome_launches++;
    browser=await chromium.launch({executablePath:chrome,headless:true,chromiumSandbox:true,env,timeout:12000});
    r.chrome_version=browser.version();r.stage="static navigation";
    const ctx=await browser.newContext({viewport:{width:1100,height:800},serviceWorkers:"block"});
    await ctx.route("**/*",route=>allowed.has(new URL(route.request().url()).origin)?route.continue():route.abort());
    const page=await ctx.newPage();page.setDefaultTimeout(8000);
    await page.goto(site+"/probe",{waitUntil:"domcontentloaded"});
    await page.getByText("mot-ready",{exact:true}).waitFor();
    r.static_script=true;r.stage="hub startup";
    hub=start("hub",hubExe,["-desktop=false","-no-runtime-file","-stdin-control","-print-ports-json",
        "-origin-addr","127.0.0.1:0","-core-addr","127.0.0.1:0","-consent-addr","127.0.0.1:0",
        "-origin-token",ot,"-core-tokens",ct+"=fixture-core","-consent-token",pt]);
    const m=JSON.parse(await line(hub.stdout)),origin="http://"+m.origin_addr,dash=new URL(m.dashboard_url).origin;
    for(const url of [origin,m.core_url,dash])check(new URL(url).hostname==="127.0.0.1","unexpected endpoint");
    allowed.add(origin);r.stage="workshop connection";r.execute_replies=0;
    page.on("request",q=>{if(new URL(q.url()).pathname.endsWith("/execute-reply"))r.execute_replies++;});
    await page.goto(site+"/index.html?"+new URLSearchParams({hub:origin,dashboard:dash,slot,token:ot}),{waitUntil:"domcontentloaded"});
    await page.locator("#connStatus.ok").waitFor();
    r.stage="scope grant";
    const opts={redirect:"error",signal:AbortSignal.timeout(30000)};
    const html=await (await fetch(dash+"/",{...opts,headers:{Authorization:"Bearer "+pt}})).text();
    const csrf=html.match(/const CSRF = "([a-f0-9]{32})"/)?.[1];check(csrf,"no player dashboard");
    const trusted=async(route,body)=>{
        const res=await fetch(dash+"/trusted/"+route,{...opts,headers:{"X-G2A-CSRF":csrf,"Content-Type":"application/json"},
            method:body?"POST":"GET",body:body&&JSON.stringify(body)});check(res.ok,"player dashboard HTTP "+res.status);return res.json();
    };
    agent=start("agent",exe,["start"],{MOT_SLOT:slot,MOT_CORE_ADDR:new URL(m.core_url).host,MOT_CORE_TOKEN:ct,MOT_LISTEN:"127.0.0.1:0",MOT_COMPANION_TOKEN:key});
    const ready=line(agent.stdout);ready.catch(()=>{});
    let prompts;
    for(let i=0;i<60;i++){prompts=(await trusted("pending")).scope_prompts??[];if(prompts.length)break;await delay(80);}
    const scope=prompts[0]?.scope;
    check(prompts.length===1&&scope.slot_id===slot&&!scope.allow_chat&&!scope.allow_visual&&!scope.allow_audio&&!Object.keys(scope.permitted_methods??{}).length,"not a single read-only prompt");
    check((await trusted("decide-scope",{prompt_id:prompts[0].prompt_id,approved:true,remember_auto_join:false})).ok,"grant failed");
    port=Number((await ready).match(/^READY 127\.0\.0\.1:(\d+)$/)?.[1]);check(port,"no candidate listener");
    r.stage="authorized observation";const o=(await control("observe")).result;
    check(o?.mode==="read_only"&&o.status==="running"&&o.public.visible_chests===2&&o.public.opened_chests===0&&o.public.timber===15&&o.suggestion===null&&o.chat_delivered===false,"wrong public observation");
    r.observed={epoch:o.epoch,rev:o.rev,status:o.status,visible_chests:o.public.visible_chests,timber:o.public.timber};
    r.stage="revocation";
    const active=s=>(s.sessions??[]).filter(x=>x.slot_id===slot&&x.state==="active");
    const sessions=active(await trusted("status"));check(sessions.length===1,"expected one session");
    check((await trusted("revoke-session",{session_id:sessions[0].session_id})).ok,"revoke failed");
    await page.locator("#btnShortage").click(); // Synthetic player input, not a Core action.
    let board;
    for(let i=0;i<50;i++){const s=await trusted("status");check(!active(s).length,"scope still active");
        board=s.slots.find(x=>x.slot_id===slot);if(board?.rev>o.rev)break;await delay(100);}
    check(board?.epoch===o.epoch&&board.rev>o.rev,"no newer public frame");
    const denied=await control("observe");
    check(denied.ok===false&&["permission_denied","not_connected","revoked"].includes(denied.error)&&Object.keys(denied).sort().join()==="error,ok","not error-only");
    r.revoked={rev:board.rev,error:denied.error};check(!r.execute_replies,"unexpected execute reply");
    const exited=once(agent,"exit");check((await control("stop")).ok,"stop failed");await bounded(exited);
    r.stage="completed";
}catch(e){
    process.exitCode=1;
    const clean=String(e.message).split("\n").filter((s,i)=>i===0||/ERROR:|spawn .*EPERM|exitCode=|Target crashed|net::ERR_|Timeout .*exceeded/.test(s)).slice(0,10).join("\n");
    r.error=[ot,ct,pt,key].reduce((s,t)=>s.replaceAll(t,"[fixture]"),clean);
}finally{
    if(browser)await browser.close();
    if(hub&&hub.exitCode===null){const ended=once(hub,"exit");hub.stdin.end("\nstop\n");try{await bounded(ended);}catch{}}
    for(const p of children)if(p.exitCode===null&&!p.signalCode){const ended=once(p,"exit");p.kill();await bounded(ended);}
    server.closeAllConnections();server.close();
    r.memory_files=fs.readdirSync(dir).filter(n=>n.includes("sqlite")).length;
    if(r.stage==="completed"&&(r.agent_exit!==0||r.hub_exit!==0||r.memory_files||r.execute_replies))process.exitCode=1;
    r.runner_exit=process.exitCode??0;
    fs.writeFileSync(path.join(dir,"receipt.json"),JSON.stringify(r,null,2));console.log(dir,r);
}
