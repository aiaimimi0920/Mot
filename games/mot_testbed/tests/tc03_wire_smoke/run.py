import pathlib, tempfile, shutil, subprocess, os, hashlib, json, threading, http.server, argparse
P=pathlib.Path;d=P(tempfile.mkdtemp(prefix='mot-qa-wire-'));print(d,flush=True)
parser=argparse.ArgumentParser(description='TC03-derived fake-decision Sokoban loopback smoke')
parser.add_argument('--project',required=True,type=P);parser.add_argument('--midot',required=True,type=P)
a=parser.parse_args();s=a.project.resolve(strict=True);e=a.midot.resolve(strict=True)
for n in ('addons','core','scenes','tests'): shutil.copytree(s/n,d/n,ignore=shutil.ignore_patterns('.env*','*.sqlite*','*.log','*.db','*.pem','*.key'))
for n in ('main.tscn','project.godot'): shutil.copy2(s/n,d/n)
(d/'.godot').mkdir()
cache=s/'.godot/global_script_class_cache.cfg'
if not cache.is_file(): raise SystemExit('Supply an already imported Mot project; missing .godot/global_script_class_cache.cfg')
shutil.copy2(cache,d/'.godot/global_script_class_cache.cfg')
shutil.copy2(P(__file__).with_name('wire.gd'),d/'wire.gd')
events=[]
class Mock(http.server.BaseHTTPRequestHandler):
 def log_message(self,*a):pass
 def do_GET(self): self.send_error(503)
 def do_POST(self):
  if self.path!='/g2a/v1/origin':
   self.send_error(503)
   return
  q=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
  p=q.get('payload',{});events.append((q.get('operation'),q.get('request_id'),p.get('kind'),p.get('text')))
  b=json.dumps(dict(g2a_version='0.0.1',request_id=q['request_id'],acceptance='accepted',result={},error=None)).encode()
  self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
h=http.server.ThreadingHTTPServer(('127.0.0.1',0),Mock)
threading.Thread(target=h.serve_forever,daemon=True).start()

env={k:os.environ[k] for k in ('SYSTEMROOT','WINDIR','PATH','PATHEXT','COMSPEC') if k in os.environ};env.update({k:str(d) for k in ('HOME','USERPROFILE','APPDATA','LOCALAPPDATA','TEMP','TMP')});env.update(MOT_ORIGIN_URL='http://127.0.0.1:'+str(h.server_port),MOT_VOICE_URL='http://127.0.0.1:'+str(h.server_port)+'/voice-offline',MOT_SKIP_AUTOSIZE='1')
for path in (P(e),d/'core/testbed_shell.gd',d/'addons/g2a_origin/g2a_origin_sdk.gd',d/'core/voice_companion_controller.gd',d/'wire.gd'): print(path.name,hashlib.sha256(path.read_bytes()).hexdigest(),flush=True)
p=None
try:
 p=subprocess.run([e,'--headless','--path',str(d),'--script','res://wire.gd'],cwd=d,env=env,capture_output=True,timeout=18)
 log=(p.stdout+p.stderr).decode('utf8','replace');(d/'engine.log').write_text(log,encoding='utf8');print(p.returncode,log)
finally:
 h.shutdown();h.server_close()
 print('MOCK',h.server_port,[x for x in events if x[0]=='origin.player_event'])
wanted=['TC03-hint','TC03-explicit-right','TC03-fresh']
commands=[(x[1],x[3]) for x in events if x[0]=='origin.player_event' and x[2]=='player_command']
stops=[x for x in events if x[0]=='origin.player_event' and x[2]=='emergency_stop']
ok=p is not None and p.returncode==0 and [x[1] for x in commands]==wanted and len({x[0] for x in commands})==3 and all(x[0] for x in commands) and len(stops)==1 and 'TC03 board_guard ok=true' in log and 'no_action_chat=true' in log and 'hint=true action=true stale=true fresh=["fresh"] status=[200, 200, 200, 409, 409, 200]' in log
receipt={'pass':ok,'case_requested':'TC03-derived-smoke','case_resolved':'TC03 / index 2 / Sokoban Workshop','mock_port':h.server_port,'commands':commands,'emergency_stop_count':len(stops),'engine_exit':p.returncode,'sha256':{path.name:hashlib.sha256(path.read_bytes()).hexdigest() for path in (e,d/'core/testbed_shell.gd',d/'addons/g2a_origin/g2a_origin_sdk.gd',d/'core/voice_companion_controller.gd',d/'wire.gd')},'limits':['scripted decisions, no provider','no complete TC03 crate placement','Stop plus A-B-A, no Stop-only proof','no mic/user profile']}
(d/'receipt.json').write_text(json.dumps(receipt,ensure_ascii=False,indent=2),encoding='utf8')
print('PASS' if ok else 'FAIL',d/'receipt.json')
raise SystemExit(0 if ok else 1)
