# -*- coding: utf-8 -*-
"""控制台交互测试：用 CDP 读真实 DOM，验证点击之后的行为。

    .venv/Scripts/python.exe server/ui_test.py

三个测试的分工：
    smoke.py            全链路（ingest -> SQLite -> MCP -> 控制台 API），不碰页面
    content.test.js     扩展的内嵌 JSON 提取
    ui_test.py（本文件） 页面行为 —— 无头 Chrome + CDP

覆盖 TC-UI-09（部分失败不隐藏）、TC-UI-08 a~d（破坏性确认文案）、
TC-UI-11 a~d（侧栏三状态）、TC-UI-05（hash 保位）、TC-UI-71（设置页滚得到最后一行）、
TC-UI-104（三个尺寸逐页无横向溢出）、TC-UI-106（首页与小窗不再有「待决策」）、
TC-IN-47（侧栏没有「洞察」，#in 落在「简报与分析」、侧栏高亮 Bot）与 TC-UI-107（「待处理」卡的数与行数一致），
TC-IN-48（数据页 ⋯「分析这些内容」）与英文界面多查知识、简报两页，。
TC-AC-02（没登录点付费功能弹登录），。

路径全部从脚本位置推导，可用这几个环境变量覆盖：
    NUTTLE_DIR       数据目录（默认 <仓库>/data）
    CHROME           浏览器可执行文件（默认自动找 Chrome / Edge）
    UI_TEST_PROFILE  Chrome user-data-dir 的父目录（默认系统 temp）
    UI_TEST_OUT      运行记录的输出路径

为什么用 Runtime.evaluate 而不是模拟鼠标：要验的是「函数产生的结果对不对」，
不是「按钮坐标对不对」；后者会因布局微调而脆断。

两条不能省的保护：
  1. dlCovers() 下的是「当前页所有商品」，所以必须先把页面筛到只剩测试商品，
     否则会真去下载用户的商品图 —— 打外网且污染 data/covers/。
     脚本里有断言兜底：当前页不是只有测试商品就中止。
  2. --user-data-dir 不能落 8.3 短路径（如 ADMINI~1，会静默失败，已知坑 7）。
     默认放系统 temp；要换位置用 UI_TEST_PROFILE=<目录>。

后续可用同一条路补：TC-UI-05（hash 保位）、TC-UI-08（破坏性确认文案）、TC-UI-11（侧栏状态）。
"""
import asyncio, io, json, os, re, shutil, sqlite3, subprocess, tempfile, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import websockets

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.environ.get('NUTTLE_DIR') or os.path.join(ROOT, 'data')
# 发版前要用 release exe 跑一遍（见 03-运行部署.md「发布前必过」），所以留个覆盖口
def _target_dir():
    # 本机 src-tauri/.cargo/config.toml 可能把编译输出挪到别处（build.target-dir）
    cfg = os.path.join(ROOT, 'src-tauri', '.cargo', 'config.toml')
    if os.path.exists(cfg):
        m = re.search(r'^\s*target-dir\s*=\s*"([^"]+)"', open(cfg, encoding='utf-8').read(), re.M)
        if m:
            return m.group(1)
    return os.path.join(ROOT, 'src-tauri', 'target')


EXE = os.environ.get('NUTTLE_EXE') or os.path.join(_target_dir(), 'debug', 'nuttle.exe')
DB = os.path.join(DATA, 'nuttle.db')


def find_chrome():
    """按 CHROME 环境变量 → 常见安装位置 → PATH 找 Chrome/Edge。"""
    if os.environ.get('CHROME'):
        return os.environ['CHROME']
    pf = [os.environ.get('ProgramFiles', r'C:\Program Files'),
          os.environ.get('ProgramFiles(x86)', r'C:\Program Files (x86)'),
          os.environ.get('LOCALAPPDATA', '')]
    for base in filter(None, pf):
        for rel in (r'Google\Chrome\Application\chrome.exe',
                    r'Microsoft\Edge\Application\msedge.exe'):
            p = os.path.join(base, rel)
            if os.path.isfile(p):
                return p
    for name in ('chrome', 'google-chrome', 'chromium', 'msedge'):
        p = shutil.which(name)
        if p:
            return p
    raise SystemExit('找不到 Chrome/Edge，用 CHROME=<路径> 指定')


CHROME = find_chrome()
# user-data-dir 不能落 ADMINI~1 短路径（会静默失败，已知坑 7），所以放系统 temp 下的固定子目录
UD = os.path.join(os.environ.get('UI_TEST_PROFILE') or tempfile.gettempdir(), 'nuttle-ui-test')
SRC = '__smokeUI__'
PNG = bytes.fromhex(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4"
    "890000000a49444154789c63000100000500010d0a2db40000000049454e44ae426082")
L = []


def log(s=''):
    print(s)
    L.append(s)


class Stub(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == '/ok.jpg':
            self.send_response(200)
            self.send_header('Content-Type', 'image/png')
            self.send_header('Content-Length', str(len(PNG)))
            self.end_headers()
            self.wfile.write(PNG)
        else:
            self.send_error(404, 'nope')

    def log_message(self, *a):
        pass


SAVED = {}   # 测试临时改掉的用户设置；中途失败也要还原（见文件末尾）
PROCS = []   # 测试起的 Chrome：中途失败也要关掉，否则下一次拿不到调试端口
APP = []     # 测试起的应用：中途失败也要正常关掉（原来失败时不关，系统代理一直指着测试实例，整台电脑的网页都经过它）


def stop_app():
    """优雅退出 nuttle：POST /api/window {quit:true}（关主窗口只藏到托盘），系统代理随之还原；
    旧版本没有这个接口，再关主窗口（那时关窗口就是退出）。
    不能 taskkill /F —— 强杀跳过还原，系统代理一直指着已退出的 8789，整台电脑断网。
    关不掉时先经接口暂停采集（它会还原系统代理）再结束进程，并在记录里写明采集被暂停了。"""
    ps = lambda c: subprocess.run(['powershell', '-NoProfile', '-Command', c], capture_output=True, text=True).stdout.strip()
    try:
        urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:8787/api/window', data=b'{"quit":true}',
            headers={'Content-Type': 'application/json'}, method='POST'), timeout=10)
    except Exception:
        pass
    ps('Get-Process nuttle,databridge -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.WaitForExit(5000); if (!$_.HasExited) { [void]$_.CloseMainWindow(); [void]$_.WaitForExit(30000) } }')
    if ps('@(Get-Process nuttle,databridge -ErrorAction SilentlyContinue).Count') in ('', '0'):
        return
    try:
        urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:8787/api/capture', data=b'{"on":false}',
            headers={'Content-Type': 'application/json'}, method='POST'), timeout=10)
        log('  ! 应用没能正常关闭：已暂停采集以还原系统代理，再结束进程。测完请在应用里重新打开采集')
    except Exception as e:
        log('  ! 应用没能正常关闭，也连不上（%s）：直接结束进程，系统代理可能要等下次启动才还原' % e)
    subprocess.run(['taskkill', '/F', '/IM', 'nuttle.exe'], capture_output=True)
    time.sleep(1)


def set_lang(lang):
    urllib.request.urlopen(urllib.request.Request(
        'http://127.0.0.1:8787/api/settings', data=json.dumps({'ui_lang': lang}).encode(),
        headers={'Content-Type': 'application/json'}, method='POST'), timeout=30)  # 还原用户设置，宁可多等


def clean_db():
    con = sqlite3.connect(DB)
    try:
        con.execute("DELETE FROM products WHERE COALESCE(source,'') = ?", (SRC,))
        con.commit()
    finally:
        con.close()


async def cdp(ws, method, params=None, _id=[0]):
    _id[0] += 1
    await ws.send(json.dumps({'id': _id[0], 'method': method, 'params': params or {}}))
    while True:
        msg = json.loads(await ws.recv())
        if msg.get('id') == _id[0]:
            return msg


async def ev(ws, expr, await_promise=False):
    r = await cdp(ws, 'Runtime.evaluate',
                  {'expression': expr, 'returnByValue': True, 'awaitPromise': await_promise})
    res = r.get('result', {}).get('result', {})
    if 'exceptionDetails' in r.get('result', {}):
        raise RuntimeError('页面报错: %s' % json.dumps(r['result']['exceptionDetails'], ensure_ascii=False)[:300])
    return res.get('value')


async def main():
    httpd = ThreadingHTTPServer(('127.0.0.1', 0), Stub)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    base = 'http://127.0.0.1:%d' % httpd.server_address[1]
    log('# TC-UI-09 前端半边：toast 是否真把「M 张失败」显示出来')
    log('# 时间: ' + time.strftime('%Y-%m-%d %H:%M:%S %z'))
    log('# HTTP 桩: %s（/ok.jpg -> 200 + 最小 PNG，其它 -> 404）' % base)
    log()

    # 只停 nuttle（以及改名前的 databridge）：用户常开着发布版占 8787，测试会静默复用它，
    # 请求就全打到 %APPDATA% 的真实库上了（已知坑 1、2）。应用无未保存状态，重启无损失。
    # 绝不 taskkill chrome —— 那会关掉用户正在用的所有浏览器窗口。
    # 我们起的 headless 用独立 user-data-dir 和动态端口，本来就不会和用户的 Chrome 冲突，
    # 收尾也只 terminate 自己那个进程。
    stop_app()

    app = subprocess.Popen([EXE], env=dict(os.environ, NUTTLE_DIR=DATA))
    APP.append(app)
    for _ in range(40):
        try:
            urllib.request.urlopen('http://127.0.0.1:8787/health', timeout=2)
            break
        except Exception:
            time.sleep(1)
    # 必须等应用起来再碰库：应用启动时才把旧名库迁成 nuttle.db，先 connect 会建出空库挡住迁移
    clean_db()
    # 界面语言临时设成「跟随系统」（浏览器 --lang=zh-CN → 中文），测完还原用户自己的设置
    SAVED['lang'] = json.loads(urllib.request.urlopen('http://127.0.0.1:8787/api/state', timeout=10).read()).get('ui_lang', '')
    set_lang('')

    # 造两个测试商品：一个 cover 可达、一个 404。直接写 products 表 ——
    # 本用例验的是前端 toast，不是提取链路，没必要绕一遍映射卡。
    con = sqlite3.connect(DB)
    try:
        for n, u in ((1, base + '/ok.jpg'), (2, base + '/missing.jpg')):
            con.execute(
                "INSERT OR REPLACE INTO products (id,title,shop,price,commission,cover,source,first_seen,last_seen) "
                "VALUES (?,?,?,?,?,?,?,?,?)",
                ('__smokeUI_%d' % n, 'UI 测试商品%d' % n, SRC + '店', 9.9, 1.0, u, SRC,
                 int(time.time()), int(time.time())))
        con.commit()
    finally:
        con.close()
    # 顺手把可能残留的封面文件删掉，保证「下载」真的发生
    for n in (1, 2):
        f = os.path.join(DATA, 'covers', '__smokeUI_%d.jpg' % n)
        if os.path.exists(f):
            os.remove(f)
    log('已造 2 个测试商品（source=%s）：1 号 cover 可达，2 号 cover 返回 404' % SRC)

    shutil.rmtree(UD, ignore_errors=True)
    # 端口给 0 = 让 Chrome 自己挑一个空闲的，实际端口写在 user-data-dir/DevToolsActivePort 第一行。
    # 这样不会和用户或别的调试实例撞端口，也就不需要去杀谁。
    chrome = subprocess.Popen([CHROME, '--headless=new', '--no-proxy-server', '--no-sandbox', '--disable-gpu',
                               '--remote-debugging-port=0', '--user-data-dir=' + UD, '--lang=zh-CN',
                               '--window-size=1400,1000', 'http://127.0.0.1:8787/#pr'])
    PROCS.append(chrome)
    # --lang 固定中文：界面语言默认跟随系统，上面的断言按中文文案写
    portfile = os.path.join(UD, 'DevToolsActivePort')
    port = None
    for _ in range(40):
        try:
            port = int(io.open(portfile, encoding='utf-8').read().splitlines()[0])
            break
        except (OSError, ValueError, IndexError):
            time.sleep(1)
    assert port, '拿不到 Chrome 的调试端口（%s 没出现）' % portfile
    log('Chrome 调试端口: %d（自动分配）' % port)
    ws_url = None
    for _ in range(40):
        try:
            targets = json.loads(urllib.request.urlopen('http://127.0.0.1:%d/json/list' % port, timeout=2).read())
            for t in targets:
                if t.get('type') == 'page' and '127.0.0.1:8787' in (t.get('url') or ''):
                    ws_url = t['webSocketDebuggerUrl']
                    break
            if ws_url:
                break
        except Exception:
            pass
        time.sleep(1)
    assert ws_url, '拿不到 CDP target'
    log('CDP target: ' + ws_url.split('/')[-1][:20] + '…')

    async with websockets.connect(ws_url, max_size=None) as ws:
        await cdp(ws, 'Runtime.enable')
        # 等首屏 poll 跑过（3 秒轮询）
        for _ in range(20):
            if await ev(ws, "typeof dlCovers === 'function' && !!window.state"):
                break
            await asyncio.sleep(1)
        log('页面就绪: dlCovers 与 state 都在')

        # 只留测试数据 —— 否则 dlCovers 会去下真实商品的主图（打外网）。
        # 测试商品自成一个来源（source=__smokeUI__）：按来源取这一页（数据页不再读发现页的搜索框 #kw，原来靠它筛）。
        # 取数、核对「本页只有测试商品」、调 dlCovers 在同一段同步代码里：dlCovers 开头同步取本页 id，中间插不进别的取数；
        # 被轮询的取数抢先作废了就重来（最多 20 次），核对不过不下载
        res = None
        for _ in range(20):
            res = json.loads(await ev(ws, """(async () => {
              prFilters = []; prSort = null; prFav = false; pagePr = 1; prWant = '%s';
              await loadPr();
              const info = { kind, n: products.length, ids: products.map(p => p.id) };
              if (kind !== 'product' || JSON.stringify([...info.ids].sort()) !== JSON.stringify(['__smokeUI_1', '__smokeUI_2'])) return JSON.stringify({ ok: false, info });
              window.__dl = dlCovers();
              return JSON.stringify({ ok: true, info });
            })()""" % SRC, await_promise=True))
            if res['ok']:
                break
            await asyncio.sleep(1)
        log('切到测试来源后: ' + json.dumps(res['info'], ensure_ascii=False))
        assert res['ok'], '当前页不是只有测试商品，中止（避免下载真实商品的图）: %s' % res['info']

        # 真的点一次「下载主图」的逻辑（上面核对通过后已在同一段代码里调起）
        await ev(ws, 'window.__dl', await_promise=True)
        await asyncio.sleep(1)
        toast_txt = await ev(ws, "$('toast').textContent")
        shown = await ev(ws, "$('toast').classList.contains('show')")
        log()
        log('调用 dlCovers() 后：')
        log('  #toast.textContent = %r' % toast_txt)
        log('  toast 可见（有 .show 类）= %s' % shown)

        assert '1 张失败' in toast_txt, 'toast 没把失败数显示出来: %r' % toast_txt
        assert '已下载 1 张' in toast_txt, 'toast 的成功数不对: %r' % toast_txt
        assert shown is True, 'toast 没显示出来'
        log('  ✓ 成功数与失败数都显示了，且 toast 处于可见状态')

        # ---- TC-UI-08：破坏性操作的二次确认与文案 ----
        # 安全约束：全程点「取消」，不发任何删除请求；
        # 测「原始记录已清过」那个分支时改的是 state.stats.raw（文案只读它），
        # 绝不真去清空 raw —— 那会删用户的真实数据。
        log()
        log('TC-UI-08 破坏性确认：')
        before_raw = await ev(ws, 'state.stats.raw')
        log('  当前 state.stats.raw = %s' % before_raw)

        # a) 真的弹确认框，而不是直接删
        await ev(ws, "window.__ask = clearParsed(); null")   # 故意不 await，让它挂在 ask() 上
        await asyncio.sleep(0.5)
        opened = await ev(ws, 'popAsk.open === true')
        title = await ev(ws, "$('paTitle').textContent")
        okbtn = await ev(ws, "$('paOk').textContent")
        msg_has_raw = await ev(ws, "$('paMsg').textContent")
        log('  a) popAsk.open=%s  标题=%r  按钮=%r' % (opened, title, okbtn))
        assert opened is True, '破坏性操作没有弹二次确认框'
        # 换词：原「清空解析数据」；M110 起标题带上来源名「清空「…」？」、问话框换成 #popAsk
        assert title.startswith('清空') and title.endswith('？') and okbtn == '清空', (title, okbtn)

        # b) 原始记录还在 -> 文案说明可恢复
        log('  b) msg=%r' % msg_has_raw)
        if before_raw and before_raw > 0:
            assert '可重新解析恢复' in msg_has_raw, msg_has_raw
            log('     ✓ 原始记录还在时，文案说明「可恢复」')
        else:
            assert '无法恢复' in msg_has_raw, msg_has_raw
            log('     ✓ 原始记录已清时，文案说明「无法恢复」')

        # d) 取消 -> 不执行删除
        await ev(ws, 'paDone(null); null')
        await ev(ws, 'window.__ask', await_promise=True)
        await asyncio.sleep(0.5)
        still_open = await ev(ws, 'popAsk.open === true')
        assert still_open is False, '取消后确认框没关掉'
        log('  d) 取消后确认框已关闭，且没有发出删除请求')

        # c) 另一个分支：把 state.stats.raw 置 0，文案应改口为「无法恢复」
        await ev(ws, 'state.stats.raw = 0; null')
        await ev(ws, "window.__ask2 = clearParsed(); null")
        await asyncio.sleep(0.5)
        msg_no_raw = await ev(ws, "$('paMsg').textContent")
        log('  c) 把 state.stats.raw 置 0 后 msg=%r' % msg_no_raw)
        assert '无法恢复' in msg_no_raw, msg_no_raw
        assert '可重新解析恢复' not in msg_no_raw, msg_no_raw
        log('     ✓ 两个分支的文案确实不同 —— 后果说明没有写死')
        await ev(ws, 'paDone(null); null')
        await ev(ws, 'window.__ask2', await_promise=True)
        await ev(ws, 'state.stats.raw = %d; null' % (before_raw or 0))

        # 解析数据条数没被动过
        after = await ev(ws, "fetch('/api/state').then(r=>r.json()).then(s=>s.stats.raw)", await_promise=True)
        # 只要没少就说明没删：用户同时在浏览、系统代理在采，条数可能变多
        assert after >= before_raw, '取消之后 raw 少了: %s -> %s' % (before_raw, after)
        log('  ✓ 全程点取消，raw 条数未变（%s）' % after)

        # ---- TC-UI-11：侧栏：平时不显示状态，出问题时底部一行提示；总开关挨着名字；插件状态在设置页 ----
        log()
        log('TC-UI-11 侧栏提示与总开关：')
        await ev(ws, 'poll()', await_promise=True)
        await asyncio.sleep(0.4)
        al = await ev(ws, "JSON.stringify({hidden: $('sideAlert').hidden, t: $('sideAlert').textContent})")
        log('  a) 在线: ' + al)
        assert '服务未响应' not in json.loads(al)['t'], al
        # b) 后端不可达 -> 提示「服务未响应」。stub 掉 fetch，不真停服务
        await ev(ws, """
            window.__origFetch = window.fetch;
            window.fetch = (u, ...a) => String(u).includes('/api/state')
                ? Promise.reject(new Error('stub: 模拟后端不可达'))
                : window.__origFetch(u, ...a);
            null""")
        # 换掉 fetch 之前已发出的定时轮询可能还在路上，晚到会用正常状态把提示盖掉：先等它落地再轮询
        await asyncio.sleep(1.5)
        await ev(ws, 'poll()', await_promise=True)
        await asyncio.sleep(0.4)
        off = await ev(ws, "JSON.stringify({hidden: $('sideAlert').hidden, t: $('sideAlert').textContent})")
        log('  b) 断开后: ' + off)
        d = json.loads(off)
        assert not d['hidden'] and '服务未响应' in d['t'], off
        await ev(ws, 'window.fetch = window.__origFetch; null')
        await ev(ws, 'poll()', await_promise=True)
        await asyncio.sleep(0.4)
        back = await ev(ws, "$('sideAlert').textContent")
        log('     恢复后: %r' % back)
        assert '服务未响应' not in back, back
        # c) 浏览器插件状态在设置页（后端半边由 smoke 的 TC-ING-15 覆盖）
        await ev(ws, "fetch('/config?scripts=3&err=')", await_promise=True)
        await ev(ws, 'poll()', await_promise=True)
        await asyncio.sleep(0.4)
        ext = await ev(ws, "$('extState').textContent")
        log('  c) 设置页插件状态: %r' % ext)
        assert ext in ('已连接', '需要更新'), ext
        # d) 采集状态胶囊与暂停状态一致（不点它：会动系统代理）。是带字的胶囊，暂停时带 off、写「已暂停」
        sw = await ev(ws, "JSON.stringify({on: !$('capTrack').classList.contains('off'), text: $('capTrack').textContent.trim(), paused: !!state.paused})")
        log('  d) 采集状态: ' + sw)
        d = json.loads(sw)
        assert d['on'] == (not d['paused']) and (d['text'] == '已暂停' if d['paused'] else (d['text'] == '记录中' or d['text'].endswith('待重连'))), sw   # v19：左栏状态牌 记录中 / N 待重连 / 已暂停
        log('     ✓ 提示只在出问题时出现；采集状态胶囊反映采集状态')

        # ---- TC-UI-05：当前页写进 URL hash，刷新不丢位置 ----
        log()
        log('TC-UI-05 hash 保位：')
        await ev(ws, "location.hash = '#sc'; null")
        await asyncio.sleep(0.6)
        v1 = await ev(ws, "JSON.stringify({view: view, hash: location.hash})")
        log('  切到采集范围: ' + v1)
        assert json.loads(v1)['view'] == 'sc', v1

        await ev(ws, 'location.reload(); null')
        await asyncio.sleep(3)                       # 等页面重载 + 首屏 poll
        for _ in range(20):                          # reload 后 execution context 是新的；等启动时那次切页跑完（先取平台清单再切，只等变量存在会在机器忙时读到初始的 ov）
            try:
                if await ev(ws, "!!document.querySelector('.page.act')"):
                    break
            except Exception:
                pass
            await asyncio.sleep(1)
        v2 = await ev(ws, "JSON.stringify({view: view, hash: location.hash})")
        log('  刷新之后:     ' + v2)
        d2 = json.loads(v2)
        assert d2['view'] == 'sc' and d2['hash'] == '#sc', '刷新后回到了别的页: %s' % v2
        log('  ✓ 刷新后仍在采集范围页，位置没丢')

        # ---- TC-UI-71：设置页随整页滚动——旧「采集范围」的固定窗口高度把设置卡压扁，「推送」以下滚不到 ----
        log()
        log('TC-UI-71 设置页滚得到最后一行：')
        for w, h in ((1280, 880), (1024, 768)):
            await cdp(ws, 'Emulation.setDeviceMetricsOverride', {'width': w, 'height': h, 'deviceScaleFactor': 1, 'mobile': False})
            await asyncio.sleep(0.6)
            r = json.loads(await ev(ws, """JSON.stringify((() => {
                // 设置分成几张卡、「高级」默认收起：取最后一个看得见的行和它所在的卡
                const rows = [...document.querySelectorAll('#page-sc .set-row')].filter(x => x.checkVisibility()), last = rows[rows.length - 1];
                const card = last.closest('.card');
                return { rows: rows.length, lastBottom: Math.round(last.getBoundingClientRect().bottom + pgY()),
                         cardBottom: Math.round(card.getBoundingClientRect().bottom + pgY()), docH: Math.round($('mainSc').getBoundingClientRect().top + $('mainSc').scrollHeight) };   // v19：窗口不滚，量内容区
            })())"""))
            log('  %d×%d: %s' % (w, h, r))
            assert r['lastBottom'] <= r['cardBottom'] + 1, '最后一行被卡片裁掉: %s' % r
            assert r['lastBottom'] <= r['docH'], '最后一行滚不到: %s' % r
        await cdp(ws, 'Emulation.clearDeviceMetricsOverride')
        log('  ✓ 设置卡没被压扁，最后一个看得见的设置行滚得到')

        # ---- TC-UI-104（DESIGN §18 第 7 条）：三个尺寸下逐页没有横向滚动；打开的抽屉不出视口 ----
        log()
        log('TC-UI-104 各尺寸无横向溢出：')
        for w, h in ((1280, 880), (1024, 768), (400, 760)):
            await cdp(ws, 'Emulation.setDeviceMetricsOverride', {'width': w, 'height': h, 'deviceScaleFactor': 1, 'mobile': False})
            await asyncio.sleep(0.6)
            bad = json.loads(await ev(ws, '''(async () => {
                const out = [], over = n => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1 && out.push(n);
                if (fcMQ.matches) {   // 400 宽是小窗：首页与两个子页
                    renderFocus(); await new Promise(r => setTimeout(r, 400)); over('fc');
                    for (const p of ['data', 'dl']) { fcOpen(p); await new Promise(r => setTimeout(r, 600)); over('fc:' + p); }
                    fcOpen(null);
                } else for (const v of ['ov', 'pr', 'dl', 'in', 'kb', 'wk', 'mk', 'sc']) { v === 'mk' ? pfGo('weixin') : tab(v); await new Promise(r => setTimeout(r, 700)); over(v); }
                // 等打开动画（从右边 24px 滑进来）真的播完再量：只等固定 400 ms 时，机器一忙就量到半路（自检 2026-10-26 偶发「drawer 824~1304」）
                drOpen('drPolicy'); await new Promise(r => setTimeout(r, 50));
                await Promise.all($('drPolicy').getAnimations().map(a => a.finished.catch(() => {})));
                const d = $('drPolicy').getBoundingClientRect();
                if (d.right > innerWidth + 1 || d.left < -1) out.push('drawer ' + Math.round(d.left) + '~' + Math.round(d.right));
                $('drPolicy').close();
                return JSON.stringify(out);
            })()''', await_promise=True))
            log('  %d×%d: %s' % (w, h, bad or '无溢出'))
            assert not bad, '%d×%d 横向溢出: %s' % (w, h, bad)
        await cdp(ws, 'Emulation.clearDeviceMetricsOverride')
        await ev(ws, "tab('ov'); null")
        log('  ✓ 三个尺寸下逐页没有横向滚动，抽屉在视口内')

        # ---- TC-UI-106：首页与小窗不再出现「待决策」；链路带第三站叫「拍板」 ----
        log()
        log('TC-UI-106 不再有「待决策」：')
        r = json.loads(await ev(ws, '''(async () => {
            tab('ov'); await new Promise(r => setTimeout(r, 700));
            const ov = $('page-ov').innerText.includes('待决策');   // 链路带已撤，不再验第三站
            try { renderFocus(); } catch (e) { return JSON.stringify({ err: String(e) }); }
            await new Promise(r => setTimeout(r, 300));
            const fc = (($('fcSt').innerText || '') + ($('fcBody').innerText || '')).includes('待决策');
            return JSON.stringify({ ov, fc });
        })()''', await_promise=True))
        log('  %s' % r)
        assert 'err' not in r and not r.get('ov') and not r.get('fc'), r
        log('  ✓ 首页与小窗没有「待决策」')

        # 顺带验证请求真的带了 ids（而不是退回 limit 全量下）
        cv = json.loads(urllib.request.urlopen(urllib.request.Request(
            'http://127.0.0.1:8787/api/covers',
            data=json.dumps({'ids': ['__smokeUI_1', '__smokeUI_2']}).encode(),
            headers={'Content-Type': 'application/json'}, method='POST'), timeout=60).read())
        log()
        log('直接打 /api/covers {ids:[两个]} -> downloaded=%s failed=%s' % (cv['downloaded'], cv['failed']))
        assert cv['downloaded'] == 1 and cv['failed'] == ['__smokeUI_2'], cv
        log('  ✓ ids 生效：只下了这两个，失败的是 404 那个')

        # ---- TC-IN-47：侧栏没有「洞察」；#in 是「简报与分析」页，算 Bot 的产出、侧栏高亮 Bot；没有「新建分析」----
        log()
        log('TC-IN-47 洞察撤出导航：')
        r = json.loads(await ev(ws, '''(async () => {
            location.hash = '#in'; await new Promise(r => setTimeout(r, 900));
            return JSON.stringify({ navIn: !!document.getElementById('navIn'), page: $('page-in').classList.contains('act'), h1: $('inTitle').textContent,
                pcAct: $('navPc').classList.contains('act'), newBtn: !!document.getElementById('inNewBtn'), picker: !!document.getElementById('cardInNew') });
        })()''', await_promise=True))
        log('  %s' % r)
        assert r == {'navIn': False, 'page': True, 'h1': '简报与分析', 'pcAct': True, 'newBtn': False, 'picker': False}, r
        await ev(ws, "tab('ov'); null")
        log('  ✓ 侧栏没有「洞察」，#in 是「简报与分析」，侧栏高亮成品，没有「新建分析」')

        # ---- TC-IN-48：数据页 ⋯ 有「分析这些内容…」，只在能点开看评论的来源出现（商品表没有）----
        log()
        log('TC-IN-48 数据页分析入口：')
        r = json.loads(await ev(ws, '''(async () => {
            tab('pr'); await new Promise(r => setTimeout(r, 1500));
            const b = $('btnAnalyze');
            return JSON.stringify({ exists: !!b, inMenu: !!b?.closest('#prMore'), kind, thread: prThread, hidden: b?.hidden, text: b?.textContent });
        })()''', await_promise=True))
        log('  %s' % r)
        assert r['exists'] and r['inMenu'] and r['text'] == '分析筛选结果…', r
        assert r['hidden'] == (not r['thread']), r
        await ev(ws, "tab('ov'); null")
        log('  ✓ ⋯ 里有「分析筛选结果…」，不能看评论的来源（%s）不显示' % r['kind'])

        # ---- TC-AC-02：没登录时点付费功能弹登录（不勾同意不发验证码），取消后照常返回提示；设置「账号」一行是「登录」 ----
        log()
        log('TC-AC-02 没登录点付费功能：')
        # 用的是真实库：已登录时没法验「没登录」这条路（不能替用户退出登录），跳过并写明
        signed = json.loads(urllib.request.urlopen('http://127.0.0.1:8787/api/account', timeout=10).read()).get('signed_in')
        if signed:
            log('  - 跳过：当前账号已登录，验不了没登录的路径（不替用户退出登录）')
        else:
            r = json.loads(await ev(ws, '''(async () => {
                const p = post('/api/kb/suggest', {});
                await new Promise(r => setTimeout(r, 800));
                // 邮箱、验证码、同意在同一屏；没勾同意点「获取验证码」只报错、不发（发送按钮不进倒数）
                const open = dlgLogin.open, step1 = !!$('lgEmail') && !!$('lgCode') && !$('lgAgree').checked;
                $('lgEmail').value = 'a@example.com'; await lgSend('lg');
                const agreeErr = !$('lgErr').hidden && !$('lgSend').disabled;
                lgDone(false);
                const res = await p;
                tab('sc'); await new Promise(r => setTimeout(r, 1200));
                const a = await (await fetch('/api/account')).json();
                return JSON.stringify({ open, step1, agreeErr, err: res.error || '', form: !!$('acEmail') && !!$('acGo'), signedIn: a.signed_in });
            })()''', await_promise=True))
            log('  %s' % r)
            assert r['open'] and r['step1'] and r['agreeErr'] and '登录后使用' in r['err'] and r['form'] and r['signedIn'] is False, r
            await ev(ws, "tab('ov'); null")
            log('  ✓ 弹出登录、不勾同意不发验证码；取消后照常拿到「登录后使用」的提示；设置里是「登录」')

        # ---- TC-UI-107：此刻「等你拍板」标题上的数 = 展开后的行数，没有事就不摆 ----
        log()
        log('TC-UI-107 等你拍板的数与行数一致：')
        r = json.loads(await ev(ws, '''(async () => {
            tab('ov'); await new Promise(r => setTimeout(r, 700));
            nw.all = true; nwRender();
            const n = nwNods().length, el = $('nwNodL'), out = { n, title: el.querySelector('h3 button')?.firstChild.textContent || '', num: el.querySelector('h3 .num')?.textContent || '', rows: el.querySelectorAll('.lk-ln').length };
            nw.all = false; nwRender();
            return JSON.stringify(out);
        })()''', await_promise=True))
        log('  %s' % r)
        assert r['rows'] == r['n'] and (r['title'], r['num']) == (('等你拍板', str(r['n'])) if r['n'] else ('', '')), r
        log('  ✓ 等你拍板 %d 条，标题上的数与行数一致' % r['n'])

        # ---- TC-UI-10：英文界面。只改测试浏览器的本地缓存，不动服务端 ui_lang（那是用户的设置）----
        log()
        log('TC-UI-10 英文界面：')
        # 应用启动时把空的 ui_lang 填成系统语言；前面 TC-UI-11 重启过应用，这里再清一次，否则页面被 syncLang 拉回中文
        set_lang('')
        await ev(ws, "localStorage.setItem('ui_lang', 'en'); location.hash = '#ov'; location.reload(); null")
        await asyncio.sleep(3)
        for _ in range(20):
            try:
                if await ev(ws, "typeof LANG !== 'undefined' && LANG === 'en'"):
                    break
            except Exception:
                pass
            await asyncio.sleep(1)
        # 界面骨架（导航、页头、按钮、表头、侧栏状态）不该再有中文；数据格子标了 translate=no，不算
        left = []
        for h in ['ov', 'pr', 'ep', 'dl', 'sc', 'scAcct', 'scAi', 'scCap', 'scPhone', 'devTools', 'mk', 'wx', 'wk', 'kb', 'in']:   # sc 开头与 devTools：设置的各组；mk：一个来源的详情；wx：微信聊天是一页；wk：在做页；kb / in：知识的主题与简报
            await ev(ws, "%s; null" % ("pfGo('weixin')" if h == 'mk' else "tab('sc'); scGo('%s')" % h if h not in ('sc',) and h[:2] in ('sc', 'de') else "tab('%s')" % h))
            await asyncio.sleep(1.2)
            left += json.loads(await ev(ws, '''JSON.stringify([...document.querySelectorAll(
                '.nav a, .subnav a, .page.act .page-hd, .page.act button:not(.tagbtn), .page.act th, .set-k, #sideAlert, .page.act .card > header h2')]
                .filter(e => !e.closest('[translate=no]')).map(e => { const c = e.cloneNode(true); c.querySelectorAll('[translate=no]').forEach(x => x.remove()); return c.textContent.trim(); }).filter(t => /[\u3400-\u9fff]/.test(t)))'''))
        nav = await ev(ws, "[...document.querySelectorAll('.nav:not(.side-src) a')].filter(a => a.checkVisibility()).map(a => (a.childNodes[1]?.textContent || a.getAttribute('aria-label')).trim()).join(' / ')")
        log('  导航: ' + nav)
        log('  界面骨架里残留的中文: %s' % (left or '无'))
        assert nav == 'New chat / Search / Now / Captured / Pieces / Projects / Bot / Settings', nav   # 新版外观：左栏顶上新会话、搜索，团队有待处理才露出，设置在左下角只有图标
        assert not left, left
        await ev(ws, "localStorage.setItem('ui_lang', 'zh'); null")
        log('  ✓ 导航、页头、按钮、表头、侧栏状态都已是英文')

    set_lang(SAVED.pop('lang'))
    chrome.terminate()
    try:
        chrome.wait(timeout=10)
    except Exception:
        chrome.kill()
    stop_app()
    APP.clear()
    httpd.shutdown()
    clean_db()
    for n in (1, 2):
        f = os.path.join(DATA, 'covers', '__smokeUI_%d.jpg' % n)
        if os.path.exists(f):
            os.remove(f)
    shutil.rmtree(UD, ignore_errors=True)
    log()
    log('已清理：测试商品、落盘封面、chrome user-data-dir')


OUT = os.environ.get('UI_TEST_OUT', os.path.join(ROOT, 'data', 'ui_test.txt'))
try:
    asyncio.run(main())
finally:
    for p in PROCS:
        if p.poll() is None:
            p.kill()
    # 失败时 main 走不到末尾的清理：测试商品与封面也要兜底删掉，别留在用户的数据里
    try:
        clean_db()
        for n in (1, 2):
            f = os.path.join(DATA, 'covers', '__smokeUI_%d.jpg' % n)
            if os.path.exists(f):
                os.remove(f)
    except Exception as e:
        print('清理测试商品失败：%s' % e)
    if 'lang' in SAVED:   # 断言失败时 main 没走到还原，这里兜底，别把用户的界面语言留成测试值
        try:
            set_lang(SAVED['lang'])
        except Exception as e:
            print('还原界面语言失败，请手动在侧栏切回：%s' % e)
    if APP:   # 中途失败：还原完设置再关掉自己起的应用
        stop_app()
os.makedirs(os.path.dirname(OUT), exist_ok=True)
io.open(OUT, 'w', encoding='utf-8', newline='').write('\n'.join(L) + '\n')
print('\nOK — 控制台交互测试通过，输出已存到', OUT)
