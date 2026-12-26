"""接口计时（规则 R2、R4）：把全部读接口在当前库上逐条计时。

    python server/perf_check.py            # 连 http://127.0.0.1:8787，只发读请求
    python server/perf_check.py --budget 150   # 安装版用 150 ms 的预算（默认 300，开发版）
    python server/perf_check.py idle       # 只量后台开销：60 秒不发请求，看应用自己用多少 CPU、写多少盘

接口清单从 src-tauri/src/api/mod.rs 的路由表自动读出（GET 全部 + 只读的 POST），不靠手写挑选：
新加的读接口不配参数也会被测到（不带参数测一次），覆盖率随代码走。
需要参数的接口用当前库里的真实数据生成参数：数据页的每个来源 × 首屏 / 翻页 / 每个可排序字段 / 每个字段的候选值（带与不带搜索词）、
详情取几条真实内容、原始记录取最热的几个接口……
每个请求连发 3 次：第 1 次（可能是冷的）单独列出，后 2 次取最慢的与预算比。会联网、会解密微信库、会起外部进程的 GET 跳过并写明原因。
结束时打印覆盖率（路由总数 / 测了 / 跳过）与超预算清单；有超预算的退出码 1（SLOW_OK 里写明原因的已知例外除外）。
"""
import json, os, re, subprocess, sys, time, urllib.parse, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASE = os.environ.get('NUTTLE_BASE', 'http://127.0.0.1:8787')
BUDGET = int(sys.argv[sys.argv.index('--budget') + 1]) if '--budget' in sys.argv else 300
OP = urllib.request.build_opener(urllib.request.ProxyHandler({}))
# 读接口里会碰外部世界的：不在这里测（各自的理由）
SKIP = {
    '/api/update': '联网查新版本',
    '/api/plugins/store': '可能联网刷新插件商店',
    '/api/feishu/chats': '联网调飞书接口',
    '/api/share-target': '起 PowerShell 查系统分享注册',
    '/api/downloads/file': '下发已下载的文件（大文件）',
    '/api/img': '本机图片缓存的单个文件',
    '/api/wechat-local/img': '解密微信图片（单张文件）',
    '/api/wechat-local/video': '微信视频文件',
    '/api/events': '推送通道，一直开着，不会答完',
    '/api/follows/remote': '问另一台电脑（走网络）',
    '/': '页面本身', '/vendor/driver.js': '静态文件', '/vendor/driver.css': '静态文件', '/i18n-en.js': '静态文件', '/i18n-en-err.json': '静态文件',
}
# 超预算但修不了的（规范第四节「修不了写明原因」）：单独列出，不算失败
SLOW_OK = {
    '/api/search': '搜响应内容要把全部原始正文（2.7 GB）读一遍，一次搜完要 7 秒、没有缓存时 45 秒，所以一段一段交：每次最多搜 0.2 秒，'
                   '再加上收尾那一小段。界面搜到就先列出来，换了词不再往下要',
}


def call(path, body=None):
    t = time.perf_counter()
    req = urllib.request.Request(BASE + path, data=None if body is None else json.dumps(body).encode(), headers={'content-type': 'application/json'})
    try:
        raw = OP.open(req, timeout=120).read()
        code = 200
    except urllib.error.HTTPError as e:
        raw, code = e.read(), e.code
    ms = (time.perf_counter() - t) * 1000
    try:
        return json.loads(raw or b'null'), ms, code
    except ValueError:
        return None, ms, code


def routes():
    src = open(os.path.join(ROOT, 'src-tauri', 'src', 'api', 'mod.rs'), encoding='utf-8').read()
    out = []
    for m in re.finditer(r'\.route\("([^"]+)",\s*((?:\w+\(\w+\)\.?)+)', src):
        for meth in re.findall(r'(\w+)\(\w+\)', m.group(2)):
            out.append((meth.upper(), m.group(1)))
    return out


def idle(secs=60):
    """后台开销：接口计时和界面计时都看不见。微信每来一条消息就整份复制 292 MB 的聊天库，是这样才量出来的（占 1~2 核、每小时写 25 GB）。
    量的时候微信要开着、有消息进来才算数。超预算返回 False"""
    if os.name != 'nt':
        print('后台开销：只在 Windows 上量')
        return True
    ps = f"""$id = (Get-NetTCPConnection -LocalPort {urllib.parse.urlparse(BASE).port} -State Listen | Select-Object -First 1).OwningProcess
$q = {{ Get-CimInstance Win32_Process -Filter "ProcessId=$id" }}
$a = & $q; Start-Sleep {secs}; $b = & $q
($b.KernelModeTime + $b.UserModeTime - $a.KernelModeTime - $a.UserModeTime) / 1e7 / {secs}
foreach ($k in 'WriteTransferCount', 'ReadTransferCount') {{ ($b.$k - $a.$k) / 1MB * 60 / {secs} }}"""
    env = {k: v for k, v in os.environ.items() if k.upper() != 'PSMODULEPATH'}   # 从 pwsh 里起 5.1 会认错模块目录
    cpu, w, r = map(float, subprocess.run(['powershell', '-NoProfile', '-Command', ps], capture_output=True, text=True, check=True, env=env).stdout.split())
    ok = cpu <= 0.3 and w <= 20
    print(f'后台开销（{secs} 秒不发请求）：CPU {cpu:.2f} 核（预算 0.3），写盘 {w:.0f} MB / 分钟（预算 20），读盘 {r:.0f} MB / 分钟{"" if ok else "  ← 超预算"}')
    return ok


def main():
    if 'idle' in sys.argv:
        sys.exit(0 if idle() else 1)
    rs = routes()
    gets = sorted({p for m, p in rs if m == 'GET'})
    cases = []   # (路由, 说明, 路径, 请求体)
    q = urllib.parse.quote
    state, _, _ = call('/api/state')
    srcs = (call('/api/products?size=1')[0] or {}).get('sources', [])
    # 数据页：每个来源，「全部来源」（*）也算一个（2026-12-26 前漏了它，排序和筛选一直在 300~650 毫秒没人知道）
    for name in ['*', *(s['name'] for s in srcs)]:
        base = f'/api/products?order_by=commission&source={q(name)}&tag=&size=25&keyword=&filters=%5B%5D'
        r, _, _ = call(base + '&page=1')
        cols = ['title', 'author', 'create_time'] if name == '*' else (r or {}).get('columns') or []   # 全部来源的表格只有这三列（poll.js）
        types = (r or {}).get('types') or {}
        cases.append(('/api/products', f'{name} 首屏', base + '&page=1', None))
        if (r or {}).get('total', 0) > 25:
            cases.append(('/api/products', f'{name} 翻页', base + '&page=2', None))
        for c in cols[:12]:
            cases.append(('/api/products', f'{name} 按 {c} 排序', base + f'&page=1&sort={q(c)}&desc=1', None))
            if types.get(c) not in ('image', 'int', 'duration_s', 'unix_s'):
                vurl = f'/api/products/values?source={q(name)}&field={q(c)}&filters=%5B%5D'
                cases.append(('/api/products/values', f'{name}.{c} 候选值', vurl, None))
                cases.append(('/api/products/values', f'{name}.{c} 候选值（搜 a）', vurl + '&q=a', None))
                like = base.replace('filters=%5B%5D', 'filters=' + q(json.dumps([{'field': c, 'op': 'like', 'value': 'a'}]))) + '&page=1'
                cases.append(('/api/products', f'{name} 按 {c} 包含 a 筛选', like, None))
                if c in ('title', 'author'):
                    cases.append(('/api/products', f'{name} 按 {c} 包含 a 筛选再按时间排', like + '&sort=create_time&desc=1', None))
    # 详情：从首页的最近内容与各来源首行取几条
    home, _, _ = call('/api/home')
    picks = []
    for g in ((home or {}).get('recent_entities') or [])[:6]:
        picks.append({'platform': g.get('key'), 'kind': g.get('kind'), 'id': g.get('id')})
    for p in picks:
        if p['platform']:
            # 本机微信的会话界面只要条数（消息在对话框里看），和界面同样的取法
            cases.append(('/api/thread', f"详情 {p['platform']}/{p['kind']}", '/api/thread?' + urllib.parse.urlencode({**p, **({'skip': 'message'} if p['platform'] == 'wechat-local' else {})}), None))
            cases.append(('/api/kb/links', '详情的分类', '/api/kb/links?' + urllib.parse.urlencode(p), None))
            cases.append(('/api/versions', '详情的旧版本', '/api/versions?' + urllib.parse.urlencode(p), None))
    # 原始记录：最热的 5 个接口
    eps = sorted((state or {}).get('endpoints') or [], key=lambda e: -(e.get('hits') or 0))[:5]
    for e in eps:
        hp = f"host={q(e['host'])}&path={q(e['path'])}"
        cases.append(('/api/raw', f"原始记录 {e['path'][:40]}", f'/api/raw?{hp}&index=0', None))
        cases.append(('/api/raw', f"原始记录翻页 {e['path'][:40]}", f'/api/raw?{hp}&index=3&total={e.get("hits", 0)}', None))
        cases.append(('/api/media', f"媒体 {e['path'][:40]}", f'/api/media?{hp}', None))
    cases.append(('/api/search', '搜响应内容「data」（第一段）', '/api/search?q=data', None))
    # 洞察
    ins, _, _ = call('/api/insights')
    for j in ((ins or {}).get('jobs') or [])[:3]:
        cases.append(('/api/insights/job', f"洞察任务 {j['id']}", f"/api/insights/job?id={j['id']}", None))
    P = lambda **s: {'scope': {'platforms': [], 'days': 0, 'since': 0, 'until': 0, 'fav': False, 'items': [], **s}, 'page': 1, 'keyword': ''}
    for d in (0, 7, 30, 90):
        cases.append(('/api/insights/preview', f'洞察预览 {d or "全部"} 天', '/api/insights/preview', P(days=d)))
    # 知识
    kb, _, _ = call('/api/kb')
    for t in ((kb or {}).get('topics') or [])[:3]:
        cases.append(('/api/kb/topic', f"知识分类 {t['id']}", f"/api/kb/topic?id={t['id']}", None))
    for t in (call('/api/things')[0] or [])[:3]:   # 被提到最多的在最前，也最慢
        cases.append(('/api/things/one', f"事物 {t['name']}（{t['mentions']} 条）", f"/api/things/one?id={t['id']}", None))
    cases.append(('/api/kb/review', '月度回顾', '/api/kb/review?month=' + time.strftime('%Y-%m'), None))
    # 搜索与聚焦数据
    for w in ('剪辑', 'a'):
        cases.append(('/api/find', f'⌘K 搜「{w}」', '/api/find?q=' + q(w), None))
    for p in sorted({s.get('platform') for s in srcs if s.get('platform')})[:6]:
        cases.append(('/api/find', f'聚焦数据 {p}', f'/api/find?platform={q(p)}&q=&page=1', None))
    # 微信本机会话（只读缓存，不刷新）
    chats, _, _ = call('/api/wechat-local/chats?refresh=0')
    for c in ((chats or {}).get('chats') or [])[:2]:
        cases.append(('/api/wechat-local/chat', '微信会话 500 条（缓存）', f"/api/wechat-local/chat?username={q(c['username'])}&limit=500&refresh=0", None))
    cases.append(('/api/wechat-local/chats', '微信会话列表（缓存）', '/api/wechat-local/chats?refresh=0', None))
    # 其余 GET：不带参数测一次
    covered = {c[0] for c in cases}
    for p in gets:
        if p not in covered and p not in SKIP:
            cases.append((p, '不带参数', p, None))
    # 跑
    over, firsts = [], []
    for route, what, path, body in cases:
        res = [call(path, body) for _ in range(3)]
        first, rest = res[0][1], max(r[1] for r in res[1:])
        code = res[-1][2]
        mark = '' if rest <= BUDGET else '  ← 已知例外' if route in SLOW_OK else '  ← 超预算'
        print(f'{rest:7.0f} ms（首次 {first:6.0f}）{code}  {route:28} {what}{mark}')
        if rest > BUDGET and route not in SLOW_OK:
            over.append((rest, route, what))
        if first > BUDGET * 3:
            firsts.append((first, route, what))
    measured = {c[0] for c in cases}
    print(f'\n覆盖：读路由 {len(gets)} 条，测了 {len(measured & set(gets))} 条（{len(cases)} 个请求），跳过 {len(set(gets) & set(SKIP))} 条：')
    for p in sorted(set(gets) & set(SKIP)):
        print(f'  - {p}：{SKIP[p]}')
    missing = set(gets) - measured - set(SKIP)
    if missing:
        print('  没测到：', ', '.join(sorted(missing)))
    for r, why in SLOW_OK.items():
        print(f'\n已知例外 {r}：{why}')
    if firsts:
        print(f'\n首次（冷）超过 {BUDGET * 3} ms 的：')
        for ms, r, w in sorted(firsts, reverse=True):
            print(f'  {ms:7.0f} ms  {r}  {w}')
    slow = call('/api/slow')[0]
    # 只慢过一两次的多半是盘冷，不算；平均时去掉最慢的那次
    slow = [x for x in slow if x['n'] >= 3] if isinstance(slow, list) else []
    if slow:
        print('\n反复超过 0.1 秒的语句（应用启动以来，3 次以上，合计最久的在前）：')
        for x in slow[:15]:
            print(f"  {x['n']} 次，平常 {(x['sum_ms'] - x['max_ms']) // (x['n'] - 1)} ms，最慢 {x['max_ms']} ms  {x['sql'][:150]}\n      {' / '.join(x['plan'])[:200]}")
    print()
    quiet = idle()
    if over:
        print(f'\n超预算（{BUDGET} ms）{len(over)} 个：')
        for ms, r, w in sorted(over, reverse=True):
            print(f'  {ms:7.0f} ms  {r}  {w}')
    if over or not quiet:
        sys.exit(1)
    print(f'\n全部在预算 {BUDGET} ms 以内')


main()
