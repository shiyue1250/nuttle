"""One controlled real-model CSV task; approve only the exact first-party script/fixture."""
import json,time,re,hashlib,urllib.request,urllib.error,zipfile,io
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
OUT=ROOT/(ROOT/'docs/evidence/.latest-pi-implementation').read_text().strip()
BASE='http://127.0.0.1:8787'
def call(path,data=None,raw=False):
    headers={}
    if isinstance(data,dict):data=json.dumps(data).encode();headers['content-type']='application/json'
    elif data is not None:headers['content-type']='application/octet-stream'
    with urllib.request.urlopen(urllib.request.Request(BASE+path,data=data,headers=headers),timeout=30) as response:
        body=response.read();return (body,dict(response.headers)) if raw else json.loads(body)
fixture=b'name,amount\nA,10\nB,20\n';result={'scope':'Actual running desktop, configured model, synthetic CSV only','passed':False};task_id=None
try:
    stamp=call('/api/bot/memory');upload=call('/api/bot/inputs?name=pi-verification.csv',fixture)
    task=call('/api/bot/files/task',{'text':'Pi接入验收：仅使用内置table_report脚本分析测试CSV并生成报告。skill=builtin:table_report，script=table_report.py，input_ids只填list_task_files返回的纯32位id，不带nuttle-input前缀或路径，args=[]。不要执行其它命令或读取其它资料。完成后用一句话交回结果。','input_ids':[upload['id']],'lang':'zh'})
    task_id=task['task_id'];result['task_id']=task_id;approved=[];deadline=time.monotonic()+240
    while time.monotonic()<deadline:
        cards=call('/api/tasks?before='+str(task_id+1)+'&limit=1')['items'];card=next((c for c in cards if c['id']==task_id),None)
        if card and card['status'] in ('done','failed','dropped','waiting'):
            if card['status']!='done':raise RuntimeError('Real model task did not finish: '+json.dumps(card,ensure_ascii=False))
            break
        for approval in call('/api/platforms')['approvals']:
            p=approval.get('payload',{})
            if p.get('task_id')!=task_id:continue
            expected=hashlib.sha256((ROOT/'src-tauri/src/ai/bot_pi/table_report.py').read_bytes()).hexdigest()
            assert approval['action']=='pi_script' and p.get('skill')=='builtin:table_report' and p.get('script')=='table_report.py'
            assert p.get('sha256')==expected and p.get('namespace')==stamp['namespace'] and p.get('epoch')==stamp['epoch'] and p.get('args')==[]
            assert len(p['inputs'])==1 and p['inputs'][0]['id']==upload['id'] and p['inputs'][0]['sha256']==hashlib.sha256(fixture).hexdigest()
            call('/api/approvals/decide',{'id':approval['id'],'approve':True,'note':'受控Pi接入验收：仅固定内置脚本与合成CSV'})
            approved.append(approval['id'])
        time.sleep(1)
    else:raise TimeoutError('Controlled real-model task exceeded 240 seconds')
    assert len(approved)==1,'Expected exactly one exact-script approval'
    ids=set(re.findall(r'/api/bot/artifacts\?id=([a-f0-9]{32})',json.dumps(card,ensure_ascii=False)))
    assert len(ids)==4,card
    from urllib.parse import unquote
    artifacts={};folder=OUT/'live-artifacts';folder.mkdir(exist_ok=True)
    for id in ids:
        body,headers=call('/api/bot/artifacts?id='+id,raw=True)
        disposition=next(v for k,v in headers.items() if k.lower()=='content-disposition')
        name=unquote(disposition.split("UTF-8''")[-1].split("utf-8''")[-1]);assert name in ['report.html','summary.json','table.csv','table.xlsx'],disposition
        (folder/name).write_bytes(body);artifacts[name]={'id':id,'bytes':len(body),'sha256':hashlib.sha256(body).hexdigest()}
    summary=json.loads((folder/'summary.json').read_text(encoding='utf-8'));assert summary['rows']==2 and summary['columns']==2
    assert next(s for s in summary['statistics'] if s['column']=='amount')['sum']=='30'
    assert zipfile.is_zipfile(folder/'table.xlsx')
    runs=call('/api/bot/runs?task_id='+str(task_id));assert runs['total']==1 and runs['list'][0]['status']=='completed'
    result.update(passed=True,approvals=approved,artifacts=artifacts,summary=summary,run=runs['list'][0],card=card)
except Exception as e:
    result['error']=str(e)
    if task_id is not None:
        try:call('/api/tasks/cancel',{'id':task_id})
        except Exception:pass
finally:
    (OUT/'live-real-model.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
    print(json.dumps({'passed':result['passed'],'task_id':task_id,'error':result.get('error')},ensure_ascii=False))
raise SystemExit(0 if result['passed'] else 1)
