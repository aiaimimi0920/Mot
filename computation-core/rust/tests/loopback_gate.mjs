// Opaque transport switch for a dedicated fixture Hub. No HTTP parser, no
// token, payload capture, stored bytes or synthesized protocol responses.
import net from "node:net";
import {createInterface} from "node:readline";
const port=Number(process.argv[2]);
if (!Number.isInteger(port)||port<1||port>65535) throw Error("invalid fixture port");
const sockets=new Set();
let up=true;
const gate=net.createServer(client=>{
    if (!up) {client.destroy();return;}
    const hub=net.connect(port,"127.0.0.1");
    for (const [a,b] of [[client,hub],[hub,client]]) {
        sockets.add(a);
        a.on("error",()=>a.destroy());
        a.on("close",()=>{sockets.delete(a);b.destroy();});
        a.pipe(b);
    }
});
gate.listen(0,"127.0.0.1",()=>console.log("READY "+gate.address().port));
const input=createInterface({input:process.stdin});
input.on("line",cmd=>{
    cmd=cmd.replace(/^\uFEFF/,""); // Windows PowerShell's redirected StreamWriter preamble
    if(cmd==="stop"){input.close();return;}
    if(!["up","down"].includes(cmd))throw Error("unexpected switch");
    up=cmd==="up";
    if(!up)for(const s of sockets)s.destroy();
    console.log(cmd);
});
input.on("close",()=>{for(const s of sockets)s.destroy();gate.close();process.stdin.unref();});
