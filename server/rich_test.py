"""详情页文章排版白名单（richHtml）的自检：在运行中的囤囤鼠界面里喂恶意 HTML，确认脚本 / 链接 / 外部资源全被去掉、排版保留。
独立 headless Chrome，不走代理（不会被记进采集）。用法：先启动囤囤鼠，再 python server/rich_test.py"""
import asyncio, json, shutil, subprocess, time, urllib.request
import websockets
CH = r'C:\Program Files\Google\Chrome\Application\chrome.exe'
JS = r'''(() => {
  const bad = `<p style="color:red;background:url(https://evil.example/x.png);position:fixed">红字</p>
    <script>window.__pwned=1</script><img src=x onerror="window.__pwned=2">
    <a href="javascript:alert(1)" style="font-weight:bold">链接</a><iframe src="https://evil.example"></iframe>
    <svg><script>window.__pwned=3</script></svg><img data-src="http://mmbiz.qpic.cn/ok/0?wx_fmt=png" onload="x()">
    <section style="text-align:center;background-color:rgb(1,2,3)"><strong>居中加粗</strong></section>
    <span data-mpvid="wxv_1" data-cover="http%3A%2F%2Fmmbiz.qpic.cn%2Fc%2F0"></span>`;
  const out = richHtml(bad);
  const d = document.createElement('div'); d.innerHTML = out;
  const checks = {
    noScript: !/<script|onerror|onload|javascript:|iframe|<svg|evil\.example|url\(|position/i.test(out),
    keepsRed: d.querySelector('p').style.color === 'red',
    keepsCenter: d.querySelector('section').style.textAlign === 'center',
    keepsBold: !!d.querySelector('section strong'),
    linkTextOnly: out.includes('链接') && !d.querySelector('a'),
    oneImg: d.querySelectorAll(':scope > img').length === 1 && d.querySelector(':scope > img').src.startsWith('https://mmbiz.qpic.cn/ok/'),
    video: !!d.querySelector('.th-vid img'),
    notPwned: !window.__pwned,
  };
  return JSON.stringify(checks);
})()'''
async def main():
    ud = r'E:\nuttle-video\tmp\richtest-ud'
    shutil.rmtree(ud, ignore_errors=True)
    ch = subprocess.Popen([CH, '--headless=new', '--no-proxy-server', '--disable-gpu', '--remote-debugging-port=9342', '--user-data-dir=' + ud, 'about:blank'])
    try:
        for _ in range(40):
            try:
                ws_url = [t for t in json.load(urllib.request.urlopen('http://127.0.0.1:9342/json')) if t['type'] == 'page'][0]['webSocketDebuggerUrl']; break
            except Exception:
                time.sleep(.3)
        async with websockets.connect(ws_url) as ws:
            n = [0]
            async def call(m, p=None):
                n[0] += 1; i = n[0]; await ws.send(json.dumps({'id': i, 'method': m, 'params': p or {}}))
                while True:
                    r = json.loads(await ws.recv())
                    if r.get('id') == i: return r
            await call('Page.enable'); await call('Page.navigate', {'url': 'http://127.0.0.1:8787/'}); await asyncio.sleep(3)
            r = await call('Runtime.evaluate', {'expression': JS, 'returnByValue': True})
            res = json.loads(r['result']['result']['value'])
            print(res)
            assert all(res.values()), res
            print('ALL OK')
    finally:
        ch.kill(); time.sleep(1); shutil.rmtree(ud, ignore_errors=True)
asyncio.run(main())
