"""界面计时（规则 U1~U5）：真实窗口里把交互逐个走一遍并计时。

    # 应用以调试端口启动（真实 WebView2 窗口，结果才可信）：
    #   PowerShell: $env:NUTTLE_WEBVIEW_ARGS='--remote-debugging-port=9340'; & <nuttle.exe>
    python server/ui_perf.py                 # 连 9340；输出存 ui_perf.json
    python server/ui_perf.py --pages pr      # 只走数据页
    python server/ui_perf.py --budget 100    # 点击到下一帧的预算（默认 100 ms）

页面里拦下全部写请求（非 GET，除只读的洞察预览）就地回假成功：不改数据、不下载、不联网、不调模型；文件框不弹。
走三类交互，每个都记「点击 / 按键到下一帧」（Event Timing）、之后的长任务、结果出来的时间（引出的请求都回来、表格不再标进行中）：
  1. 按钮：每页可见的按钮、链接、表格行、开关逐个点（同类的只点 2 个），点开弹窗的把弹窗里的按钮也点一遍；
  2. 输入框：每页可见的文本框逐字打「ab」，记每个字；
  3. 数据页：每个来源 × 每个可筛选的列：打开筛选 → 逐字打 → 回车应用 → 点筛选标签的 ✕ 清空，记每一步到表格更新完。
另外每一步都看有没有「长列表没跳过屏幕外的行」（80 行、1500 个元素以上又没用 content-visibility）：有就列出来，算不通过。
写操作本身（真的写库）不在这里测：用独立实例（NUTTLE_DIR 指向库副本）手动或另写脚本。
"""
import asyncio, json, os, sys, time, urllib.request
import websockets

PORT = int(os.environ.get('NUTTLE_CDP', '9340'))
ARGS = sys.argv[1:]
PAGES = ARGS[ARGS.index('--pages') + 1].split(',') if '--pages' in ARGS else ['ov', 'pr', 'ep', 'dl', 'in', 'kb', 'mk', 'sc', 'wx', 'pc', 'pj', 'as', 'bot', 'tm']
BUDGET = int(ARGS[ARGS.index('--budget') + 1]) if '--budget' in ARGS else 100
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ui_perf.json')
CAP = 70
LONG = []

INJECT = r"""
(() => {
  const real = window.fetch.bind(window);
  window.__pending = 0; window.__ev = []; window.__lt = []; window.__blocked = [];
  performance.setResourceTimingBufferSize(100000);   // 默认只记 250 条请求，扫到后面就记不下了
  // 用 POST 发的读取（Bot 工作台、转发、手册……）：拦下回空数据，页面就画不出来，后面全点不到
  const RO = ['load', 'recent', 'forward.list', 'forward.read', 'flowbook.get', 'brief.open', 'brief.read', 'control.folders', 'capture.list', 'capture.inspect', 'outbox.open', 'outbox.preview', 'model'];
  const reads = o => { try { return RO.includes(JSON.parse(o.body).action); } catch { return false; } };
  window.fetch = async (u, o) => {
    if (typeof u === 'string') u = u.replace('auto=1', 'auto=0');   // auto=1 的读取会真的起一次 AI 整理
    const url = typeof u === 'string' ? u : u.url, m = (o?.method || 'GET').toUpperCase();
    if (m !== 'GET' && !url.endsWith('/api/insights/preview') && !reads(o)) {
      window.__blocked.push(m + ' ' + url.replace(location.origin, '').split('?')[0]);
      await new Promise(r => setTimeout(r, 30));
      return new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } });
    }
    // 后台自己定时发的、联网的（查更新）：界面不等它，不算在「结果出来」里
    if (/\/api\/(update|plugins\/store|feishu\/chats)(\?|$)/.test(url.replace(location.origin, ''))) return real(u, o);
    window.__pending++;
    try { return await real(u, o); } finally { window.__pending--; }
  };
  window.open = () => null;
  // 终端视图一连上就会起真的命令行会话：给一个连不上的
  window.WebSocket = class extends EventTarget { constructor() { super(); this.readyState = 3; setTimeout(() => this.onclose?.({}), 0); } send() {} close() {} };
  // 文件框（「导入」）：真弹出来会挂在真实窗口上，主窗口被禁用、关不掉
  const click = HTMLInputElement.prototype.click;
  HTMLInputElement.prototype.click = function () { if (this.type !== 'file') click.call(this); };
  new PerformanceObserver(l => l.getEntries().forEach(e => window.__ev.push({ s: e.startTime, d: e.duration, ps: e.processingStart, pe: e.processingEnd, iid: e.interactionId, n: e.name })))
    .observe({ type: 'event', buffered: true, durationThreshold: 16 });
  new PerformanceObserver(l => l.getEntries().forEach(e => window.__lt.push({ s: e.startTime, d: e.duration }))).observe({ type: 'longtask', buffered: true });
  const SEL = 'button, [onclick], a[href^="#"], .track, summary, [role=button], [role=tab], input[type=checkbox], input[type=radio], tr.clickrow';
  const ok = el => {
    if (el.matches('a[href^="http"], a[href^="/api"], a[download], [onclick*="win("]')) return false;
    if (el.disabled || el.closest('[hidden], .page:not(.act), dialog:not([open])')) return false;
    // 收起的折叠区里的东西看不见（Chrome 只是不画，仍算得出位置）；折叠区自己的标题除外
    for (let d = el.closest('details:not([open])'); d; d = d.parentElement?.closest('details:not([open])'))
      if (!(el.matches('summary') && el.parentElement === d)) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) return false;
    const cs = getComputedStyle(el);
    return cs.visibility !== 'hidden' && cs.display !== 'none';
  };
  const keyOf = el => {
    const oc = (el.getAttribute('onclick') || el.getAttribute('onchange') || '').replace(/'[^']*'|"[^"]*"|`[^`]*`|\d+/g, '#').slice(0, 80);
    const host = el.parentElement?.closest('[id]')?.id || '';
    const txt = (el.getAttribute('aria-label') || el.title || el.textContent || '').trim().replace(/\s+/g, ' ').replace(/^(.{24}).*/u, '$1');
    const g = el.closest('.page, dialog') ? '' : 'G:';
    return [g + (el.id ? '#' + el.id : `${host}>${el.tagName.toLowerCase()}.${[...el.classList].sort().join('.')}:${oc}` + (oc ? '' : ':' + txt.replace(/\d+/g, '#'))), txt];
  };
  // 行很多、又没跳过屏幕外的列表：一次全排，几百行就卡（看板、群分享、交付物都出过）。只数每次都要排的，标了跳过的块里面不算；表格行用不了这个属性，不算；每个列表只报一次
  const told = new Set();
  window.__long = () => [...document.querySelectorAll('body *')].flatMap(e => {
    if (e.childElementCount < 80 || !e.checkVisibility() || e.closest('svg, table')) return [];
    const all = [...e.querySelectorAll('*')], who = e.id ? '#' + e.id : `#${e.closest('[id]')?.id} .${[...e.classList].join('.')}`;
    if (all.length < 1500 || told.has(who)) return [];
    const skip = new Set(all.filter(k => getComputedStyle(k).contentVisibility === 'auto').flatMap(k => [...k.querySelectorAll('*')])), n = all.length - skip.size;
    if (n < 1500) return [];
    told.add(who);
    return [`${who} ${e.childElementCount} 行 ${n} 个元素`];
  });
  window.__cands = within => {
    const all = [...(within ? document.querySelector(within) : document).querySelectorAll(SEL)], out = [], seen = {};
    all.forEach((el, i) => {
      if (!ok(el)) return;
      const [k, txt] = keyOf(el);
      const n = seen[k] = (seen[k] || 0) + 1;
      if (n <= 2) out.push({ key: k + '#' + n, txt, i });
    });
    return out;
  };
  window.__inputs = () => [...document.querySelectorAll('input[type=text], input:not([type]), input[type=search], textarea')]
    .map((el, i) => ({ el, i })).filter(({ el }) => ok(el) && !el.readOnly).map(({ el, i }) => ({ i, id: el.id || el.placeholder || el.className }));
  window.__pos = (within, i, inputs) => {
    const list = inputs ? [...document.querySelectorAll('input[type=text], input:not([type]), input[type=search], textarea')] : [...(within ? document.querySelector(within) : document).querySelectorAll(SEL)];
    const el = list[i];
    if (!el) return null;
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = el.getBoundingClientRect(), x = r.left + Math.min(r.width / 2, 20), y = r.top + r.height / 2;
    if (x < 0 || y < 0 || x > innerWidth || y > innerHeight) return null;
    const hit = document.elementFromPoint(x, y);
    if (!hit || !(hit === el || el.contains(hit) || hit.contains(el) || hit.closest('label') === el.closest('label') && el.closest('label'))) return { cover: hit ? hit.tagName + '.' + hit.className : 'none' };
    return { x, y };
  };
  window.__reset = page => {
    try { drvCur?.destroy?.(); } catch {}
    document.getElementById('thPop')?.remove();
    document.querySelectorAll('dialog[open]').forEach(d => d.close());
    // 折叠区不收：点开标题后，下一轮才点得到里面的按钮（下拉筛选、开发者工具）
    document.querySelectorAll('[popover]').forEach(p => { try { p.hidePopover(); } catch {} });
    if (typeof view !== 'undefined' && view !== page) tab(page);
  };
  // 结果出来：请求都回来了、看得见的元素没有还标着进行中的（切走的页里留着的「读取中…」不算），且安静 250 ms；返回从 since（动作开始）到安静开始的毫秒数
  window.__idle = (max, since) => new Promise(r => { const t0 = since ?? performance.now(); let quiet = 0; const f = () => {
    const busy = window.__pending || [...document.querySelectorAll('[aria-busy="true"]')].some(e => e.checkVisibility());
    quiet = busy ? 0 : quiet + 25; (quiet >= 250 || performance.now() - t0 > max) ? r(Math.max(0, Math.round(performance.now() - t0 - quiet))) : setTimeout(f, 25); }; f(); });
})();
"""


class C:
    def __init__(self, ws):
        self.ws, self.n, self.fut = ws, 0, {}

    async def reader(self):
        async for m in self.ws:
            d = json.loads(m)
            if 'id' in d and d['id'] in self.fut:
                self.fut.pop(d['id']).set_result(d)

    async def call(self, method, **p):
        self.n += 1
        f = asyncio.get_running_loop().create_future()
        self.fut[self.n] = f
        await self.ws.send(json.dumps({'id': self.n, 'method': method, 'params': p}))
        r = await asyncio.wait_for(f, 120)
        if 'error' in r:
            raise RuntimeError(r['error'])
        return r.get('result', {})

    async def ev(self, expr, aw=False):
        r = await self.call('Runtime.evaluate', expression=expr, returnByValue=True, awaitPromise=aw)
        if 'exceptionDetails' in r:
            raise RuntimeError(json.dumps(r['exceptionDetails'], ensure_ascii=False)[:300])
        return r['result'].get('value')


async def ready(c):
    for _ in range(150):
        try:
            if await c.ev("typeof tab === 'function' && document.readyState === 'complete' && typeof __cands === 'function'"):
                return
        except Exception:
            pass
        await asyncio.sleep(0.2)
    raise SystemExit('页面没加载出来')


async def measure(c, act, rows, rec):
    """做一个动作（协程），记下它到下一帧、长任务、结果出来的时间"""
    t0 = await c.ev('performance.now()')
    await act()
    await asyncio.sleep(0.05)
    try:
        settle = await c.ev(f'__idle(15000, {t0})', True)
    except Exception:
        await ready(c)
        settle = None
    await asyncio.sleep(0.15)
    d = json.loads(await c.ev(f"JSON.stringify({{ long: __long(), ev: __ev.filter(e => e.s >= {t0} - 5 && e.iid), lt: __lt.filter(e => e.s >= {t0}),"
                              f" res: performance.getEntriesByType('resource').filter(e => e.startTime >= {t0} && e.initiatorType === 'fetch').map(e => [e.name.replace(location.origin, '').split('?')[0], Math.round(e.duration)]) }})"))
    rec.update(inp=max((e['d'] for e in d['ev']), default=0), lt=round(max((e['d'] for e in d['lt']), default=0)), settle=settle,
               get=sorted(d['res'], key=lambda x: -x[1])[:3])
    rows.append(rec)
    for x in d['long']:
        LONG.append(f"{rec['page']}  {x}")
        print('长列表没跳过屏幕外的行：', LONG[-1], flush=True)
    flag = '  ←' if rec['inp'] > BUDGET or (settle or 0) > 1000 else ''
    print(f"{rec['kind']:5} {rec['page']:10} 到下一帧 {rec['inp']:4.0f}  长任务 {rec['lt']:4}  结果 {str(settle):>5} ms  {rec['what'][:56]}{flag}", flush=True)


async def click_at(c, x, y):
    for t in ('mouseMoved', 'mousePressed', 'mouseReleased'):
        await c.call('Input.dispatchMouseEvent', type=t, x=x, y=y, button='left', clickCount=1)


async def key(c, ch):
    if ch == '\n':
        await c.call('Input.dispatchKeyEvent', type='keyDown', key='Enter', code='Enter', windowsVirtualKeyCode=13)
        await c.call('Input.dispatchKeyEvent', type='keyUp', key='Enter', code='Enter', windowsVirtualKeyCode=13)
    else:
        await c.call('Input.dispatchKeyEvent', type='keyDown', key=ch, text=ch)
        await c.call('Input.dispatchKeyEvent', type='keyUp', key=ch)


async def buttons(c, page, rows, gvis, dlg_done):
    vis, n, stuck = set(), 0, 0
    while n < CAP:
        try:
            await c.ev(f'__reset({json.dumps(page)})')
            await c.ev('__idle(6000)', True)
            cands = await c.ev('__cands(null)')
        except Exception as e:
            stuck += 1
            if stuck > 5:
                raise SystemExit(f'{page} 页出错，走不下去：{str(e)[:300]}')
            await ready(c)
            continue
        stuck = 0
        nxt = [x for x in cands if x['key'] not in vis and x['key'] not in gvis]
        if not nxt:
            return
        cand = nxt[0]
        (gvis if cand['key'].startswith('G:') else vis).add(cand['key'])
        n += 1
        if not await one_click(c, page, None, cand, rows):
            continue
        dlg = await c.ev("document.querySelector('dialog[open]')?.id || ''")
        if dlg and dlg not in dlg_done:
            dlg_done.add(dlg)
            await asyncio.sleep(0.4)   # 弹窗打开动画期间点不进去（命中弹窗本身），等它放稳
            dv = set()
            for _ in range(8):
                if not await c.ev(f"!!document.querySelector('#{dlg}[open]')"):
                    break
                # 上一下点开了叠在上面的弹窗（如结论里点原话开详情）：关掉，回到这个弹窗接着点
                await c.ev(f"document.querySelectorAll('dialog[open]:not(#{dlg})').forEach(d => d.close())")
                dc = [x for x in await c.ev(f"__cands('#{dlg}')") if x['key'] not in dv]
                if not dc:
                    break
                dv.add(dc[0]['key'])
                await one_click(c, page + '/' + dlg, f'#{dlg}', dc[0], rows)


async def one_click(c, page, within, cand, rows):
    pos = await c.ev(f'JSON.stringify(__pos({json.dumps(within)}, {cand["i"]}))')
    pos = json.loads(pos) if pos else None
    if not pos or 'cover' in pos:
        rows.append({'kind': 'click', 'page': page, 'what': cand['txt'] + ' ' + cand['key'], 'skip': (pos or {}).get('cover', 'offscreen')})
        return False
    await measure(c, lambda: click_at(c, pos['x'], pos['y']), rows, {'kind': 'click', 'page': page, 'what': f"{cand['txt']}  {cand['key']}"})
    return True


async def inputs(c, page, rows):
    await c.ev(f'__reset({json.dumps(page)})')
    await c.ev('__idle(6000)', True)
    for inp in await c.ev('__inputs()'):
        pos = json.loads(await c.ev(f'JSON.stringify(__pos(null, {inp["i"]}, true))') or 'null')
        if not pos or 'cover' in pos:
            continue
        await click_at(c, pos['x'], pos['y'])
        for ch in 'ab':
            await measure(c, lambda ch=ch: key(c, ch), rows, {'kind': 'type', 'page': page, 'what': f"{inp['id']} 打「{ch}」"})
        await c.ev(f"(() => {{ const el = [...document.querySelectorAll('input[type=text], input:not([type]), input[type=search], textarea')][{inp['i']}]; el.value = ''; el.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()")
        await c.ev('__idle(6000)', True)


async def data_filters(c, rows):
    """数据页：每个来源 × 每个可筛选的列：开筛选 → 逐字打 → 回车应用 → 清空"""
    srcs = await c.ev("(sideSources || []).map(s => s.name)")
    for src in srcs:
        await measure(c, lambda: c.ev(f"sideOpen({json.dumps(src)})"), rows, {'kind': 'data', 'page': 'pr', 'what': f'{src} 打开（脚本调用，只看结果时间）'})
        heads = await c.ev("[...document.querySelectorAll('#prHead .th-f')].map((b, i) => i)")
        for h in heads[:8]:
            col = await c.ev(f"document.querySelectorAll('#prHead .th-f')[{h}]?.closest('th')?.innerText.replace('▾', '').trim()")
            pos = await c.ev(f"(() => {{ const b = document.querySelectorAll('#prHead .th-f')[{h}]; b.scrollIntoView({{block:'center', inline:'center'}}); const r = b.getBoundingClientRect(); return JSON.stringify({{x: r.left + r.width / 2, y: r.top + r.height / 2}}); }})()")
            pos = json.loads(pos)
            await measure(c, lambda: click_at(c, pos['x'], pos['y']), rows, {'kind': 'data', 'page': 'pr', 'what': f'{src} · {col} 打开筛选'})
            if not await c.ev("!!document.getElementById('fpKw')"):
                await c.ev("document.getElementById('thPop')?.remove()")
                continue
            for ch in 'a':
                await measure(c, lambda ch=ch: key(c, ch), rows, {'kind': 'data', 'page': 'pr', 'what': f'{src} · {col} 筛选里打「{ch}」'})
            await measure(c, lambda: key(c, '\n'), rows, {'kind': 'data', 'page': 'pr', 'what': f'{src} · {col} 回车应用「包含 a」'})
            chip = await c.ev("(() => { const a = document.querySelector('#prChips a'); if (!a) return null; a.scrollIntoView({block:'center'}); const r = a.getBoundingClientRect(); return JSON.stringify({x: r.left + r.width / 2, y: r.top + r.height / 2}); })()")
            if chip:
                chip = json.loads(chip)
                await measure(c, lambda: click_at(c, chip['x'], chip['y']), rows, {'kind': 'data', 'page': 'pr', 'what': f'{src} · {col} 清空筛选'})


async def main():
    pg = next(t for t in json.loads(urllib.request.urlopen(f'http://127.0.0.1:{PORT}/json').read()) if t['type'] == 'page' and '8787' in t.get('url', ''))
    rows = []
    async with websockets.connect(pg['webSocketDebuggerUrl'], max_size=2 ** 26) as ws:
        c = C(ws)
        rd = asyncio.create_task(c.reader())
        await c.call('Page.enable')
        sid = (await c.call('Page.addScriptToEvaluateOnNewDocument', source=INJECT))['identifier']
        await c.call('Page.reload', ignoreCache=True)   # 窗口本来就在这一页：要重新加载注入才生效
        await asyncio.sleep(1)
        await ready(c)
        await asyncio.sleep(4)
        try:
            gvis, dlg_done = set(), set()
            for page in PAGES:
                await buttons(c, page, rows, gvis, dlg_done)
                await inputs(c, page, rows)
                if page == 'pr':
                    await data_filters(c, rows)
        finally:
            await c.call('Page.removeScriptToEvaluateOnNewDocument', identifier=sid)
            await c.call('Page.reload', ignoreCache=True)
            rd.cancel()
            json.dump(rows, open(OUT, 'w', encoding='utf-8'), ensure_ascii=False, indent=0)
    done = [r for r in rows if 'inp' in r]
    bad = [r for r in done if r['inp'] > BUDGET or (r['settle'] or 0) > 1000]
    print(f"\n走了 {len(done)} 个交互（按钮 {sum(r['kind'] == 'click' for r in done)}、打字 {sum(r['kind'] == 'type' for r in done)}、"
          f"数据页筛选 {sum(r['kind'] == 'data' for r in done)}），跳过 {len(rows) - len(done)} 个（被遮住 / 在屏幕外）")
    if LONG:
        print(f'长列表没跳过屏幕外的行 {len(LONG)} 个：', *LONG, sep='\n  ')
    if bad:
        print(f'超预算（到下一帧 > {BUDGET} ms 或结果 > 1 s）{len(bad)} 个：')
        for r in sorted(bad, key=lambda r: -max(r['inp'], r['settle'] or 0)):
            print(f"  到下一帧 {r['inp']:4.0f}  结果 {r['settle']} ms  {r['page']}  {r['what'][:70]}  {r['get'][:2]}")
    if bad or LONG:
        sys.exit(1)
    print('全部在预算以内')


asyncio.run(main())
