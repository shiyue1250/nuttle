"""Exercise the production full-SDK adapter using a bounded local model/host fixture."""
import json,os,queue,shutil,subprocess,threading,time,tempfile,base64,struct,zlib,hashlib
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer

REPO=Path(__file__).resolve().parents[1]
OUT=REPO/Path((REPO/'docs/evidence/.latest-pi-implementation').read_text().strip())
SDK=Path('E:/nuttle-runtime-eval/pi152-vs-dsh022-20261120')
NODE=Path(os.environ.get('NUTTLE_PI_TEST_NODE','C:/Program Files/nodejs/node.exe'))
ADAPTER=SDK/'adapter-production.mjs'
shutil.copyfile(REPO/'src-tauri/pi-runtime/adapter.mjs',ADAPTER)
state={};results=[]
class Handler(BaseHTTPRequestHandler):
 def log_message(self,*args):pass
 def reply(self,v):
  self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(json.dumps(v).encode())
 def do_POST(self):
  b=json.loads(self.rfile.read(int(self.headers['Content-Length'])));state['requests'].append({'path':self.path,'body':b})
  if self.path=='/operation':
   if b['phase']=='begin':
    intent=hashlib.sha256(json.dumps([b['toolName'],b['arguments'],b['callId']],sort_keys=True).encode()).hexdigest()
    if intent in state['operations']:self.reply({'status':'cached','result':state['operations'][intent]})
    else:self.reply({'status':'new','intent':intent})
   else:state['operations'][b['intent']]=b['result'];self.reply({'ok':True})
   return
  if self.path=='/approval':self.reply({'outcome':'rejected' if state['mode']=='deny' else 'allowed-once'});return
  if self.path=='/mcp':self.reply({'jsonrpc':'2.0','id':b['id'],'result':{'content':[{'type':'text','text':'HOST_TOOL_PROOF'}]}});return
  if self.path!='/v1/chat/completions':self.send_error(404);return
  count=sum(m.get('role')=='tool' for m in b['messages']);mode=state['mode'];tool=None;args={}
  if mode=='cancel':time.sleep(5)
  if count==0 or (mode in ('dedupe','repeat') and count==1):
   if mode in ('files','deny'):tool='write';args={'path':'nested/report.txt','content':'ACTUAL_PI_FILE_PROOF'}
   elif mode=='outside':tool='read';args={'path':str(state['outside'])}
   elif mode=='host':tool='nuttle__recall_memory';args={'q':'test'}
   elif mode in ('shell','shell-cancel'):tool='powershell';args={'command':('Start-Sleep -Seconds 7; ' if mode=='shell-cancel' else '')+"Set-Content -LiteralPath '"+str(state['work']/'shell.txt')+"' -Value 'SHELL_PROOF'"}
   elif mode in ('dedupe','repeat'):tool='powershell';args={'command':"Add-Content -LiteralPath '"+str(state['work']/'once.txt')+"' -Value 'ONCE'"}
  delta={'role':'assistant','tool_calls':[{'index':0,'id':'stable-retry-call' if mode=='dedupe' else 'test-'+str(count),'type':'function','function':{'name':tool,'arguments':json.dumps(args)}}]} if tool else {'role':'assistant','content':'SDK_TASK_DONE'}
  try:
   self.send_response(200);self.send_header('Content-Type','text/event-stream');self.end_headers()
   for d,r in [(delta,None),({},'tool_calls' if tool else 'stop')]:
    frame={'id':'test','object':'chat.completion.chunk','created':int(time.time()),'model':'nuttle-model','choices':[{'index':0,'delta':d,'finish_reason':r}]}
    self.wfile.write(('data: '+json.dumps(frame)+'\n\n').encode())
   self.wfile.write(b'data: [DONE]\n\n');self.wfile.flush()
  except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):pass
server=ThreadingHTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
def run(mode):
 base=Path(tempfile.mkdtemp(prefix='nuttle-pi-production-'));work=base/'workspace';work.mkdir();outside=base/'secret.txt';outside.write_text('MUST_NOT_READ')
 state.update(mode="files" if mode=="project-path" else mode,work=work,outside=outside,requests=[],operations={})
 config={'url':f'http://127.0.0.1:{server.server_port}','modelToken':'fixture-model','toolToken':'fixture-tools','cwd':(chr(92)*2+'?'+chr(92)+str(work)) if mode=='project-path' else str(work),'runDir':str(base),'system':'Execute the requested test using your tools.','main':mode=='images','contextWindow':32768,'outputBudget':2048,'tools':[{'function':{'name':'nuttle__recall_memory','description':'Fixture host memory tool','parameters':{'type':'object','properties':{'q':{'type':'string'}}}}}]}
 (base/'config.json').write_text(json.dumps(config),encoding='utf-8');env={k:os.environ[k] for k in ['SystemRoot','WINDIR','PATH','TEMP','TMP','ProgramFiles'] if k in os.environ};env.update(HOME=str(base/'home'),USERPROFILE=str(base/'home'),PI_CODING_AGENT_DIR=str(base/'agent'))
 p=subprocess.Popen([str(NODE),str(ADAPTER),str(base/'config.json')],env=env,cwd=base,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding='utf-8',creationflags=0x08000000);q=queue.Queue();events=[];errors=[]
 def read():
  for line in p.stdout:
   v=json.loads(line);events.append(v);q.put(v)
 threading.Thread(target=read,daemon=True).start()
 threading.Thread(target=lambda:errors.extend(p.stderr.readlines()),daemon=True).start()
 def send(v):p.stdin.write(json.dumps(v)+'\n');p.stdin.flush()
 result={'mode':mode,'pid':p.pid,'workspace':str(work)};started=time.monotonic()
 try:
  f=q.get(timeout=30);assert f.get('type')=='ready',f
  prompt='Only this task marker: '+mode
  if mode=='images':
   def chunk(t,b):return struct.pack('>I',len(b))+t+b+struct.pack('>I',zlib.crc32(t+b)&0xffffffff)
   png=b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',32,32,8,6,0,0,0))+chunk(b'IDAT',zlib.compress((b'\0'+bytes([220,20,20,255])*32)*32))+chunk(b'IEND',b'')
   prompt=json.dumps({'prompt':prompt,'images':[{'type':'image','mimeType':'image/png','data':base64.b64encode(png).decode()}]})
  send({'op':'prompt','text':prompt});cancelled=False;deadline=time.monotonic()+35
  while time.monotonic()<deadline:
   if mode in ('cancel','shell-cancel') and not cancelled and state['requests'] and (mode=='cancel' or any(r['path']=='/approval' for r in state['requests'])) and time.monotonic()-started>2.8:
    send({'op':'cancel'});cancelled=True
   try:f=q.get(timeout=.1)
   except queue.Empty:
    if p.poll() is not None:raise RuntimeError('Early exit: '+''.join(errors))
    continue
   if f['type']=='error':raise RuntimeError(f['message'])
   if f['type']=='done':break
  else:raise TimeoutError(mode)
  send({'op':'close'});p.stdin.close();p.wait(timeout=10);assert p.returncode==0
  if mode=='shell-cancel':time.sleep(8)
  reqs=state['requests'];tool_results=[m for r in reqs if r['path']=='/v1/chat/completions' for m in r['body']['messages'] if m.get('role')=='tool']
  if mode in ('files','project-path'):assert (work/'nested/report.txt').read_text()=='ACTUAL_PI_FILE_PROOF'
  if mode=='deny':assert not (work/'nested/report.txt').exists();assert any('denied' in str(m).lower() for m in tool_results)
  if mode=='outside':assert any('outside' in str(m).lower() for m in tool_results);assert not any('MUST_NOT_READ' in str(m) for m in tool_results)
  if mode=='host':assert any('HOST_TOOL_PROOF' in str(m) for m in tool_results)
  if mode=='shell':assert (work/'shell.txt').read_text().strip()=='SHELL_PROOF'
  if mode=='dedupe':assert (work/'once.txt').read_text().splitlines()==['ONCE'];assert sum(r['path']=='/approval' for r in reqs)==1
  if mode=='repeat':assert (work/'once.txt').read_text().splitlines()==['ONCE','ONCE'];assert sum(r['path']=='/approval' for r in reqs)==2
  if mode=='shell-cancel':assert cancelled and any(r['path']=='/approval' for r in reqs) and not (work/'shell.txt').exists()
  if mode=='images':assert any(x.get('type')=='image_url' for r in reqs if r['path']=='/v1/chat/completions' for m in r['body']['messages'] for x in m.get('content',[]) if isinstance(x,dict))
  assert list((base/'sessions').glob('*.jsonl')),'No actual SDK persisted session'
  result.update(passed=True,exitCode=p.returncode,events=events,requests=reqs,seconds=round(time.monotonic()-started,3))
 except Exception as e:result.update(passed=False,error=str(e),events=events,stderr=''.join(errors),requests=state['requests'])
 finally:
  if p.poll() is None:
   try:send({'op':'close'});p.stdin.close();p.wait(timeout=10)
   except Exception:p.terminate();p.wait(timeout=5)
  results.append(result);(OUT/'sdk-production-tests.json').write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding='utf-8');print(mode,result['passed'],result.get('error',''),flush=True)
try:
 for mode in ['files','project-path','deny','outside','host','images','shell','dedupe','repeat','cancel','shell-cancel']:run(mode)
finally:server.shutdown()
raise SystemExit(0 if all(r['passed'] for r in results) else 1)
