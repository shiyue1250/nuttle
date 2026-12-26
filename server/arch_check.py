"""写法检查。R12：打开库以后才建的索引全在 store::LATE 那张表里（见 late_index）；R1：异步函数里不直接碰数据库。

    python server/arch_check.py

扫 src-tauri/src 下全部 .rs（跳过 #[cfg(test)] 之后的测试代码），在 `async fn` 的函数体里找两类写法：
  1. 直接取库：`.db()`、`.reader()`、`db.lock()`；
  2. 调用「碰库的同步函数」：参数里带 app / Shared / App / Mutex<Connection> / AppHandle、函数体里直接取库的同步函数。
它们不在 `blocking(…)`、`store::with_db(…)`、`with_reader(…)`、`spawn_blocking(…)`、`read_outside(…)`、`block_in_place(…)`
的参数里，就算违规——会在异步线程上等全局库锁或查库，系统代理与所有接口共用这组线程。
有违规时列出 文件:行 并以退出码 1 结束；没有则打印扫描了多少。
限度：只认得这几种写法；经第三层（同步函数再调同步函数）间接碰库的，靠第二层的函数名单覆盖大部分，覆盖不到的靠审查。
"""
import os, re, sys

SRC = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'src-tauri', 'src')
OK_CALLS = ('blocking', 'with_db', 'with_reader', 'spawn_blocking', 'read_outside', 'block_in_place')
DB = re.compile(r'\.db\(\)|\.reader\(\)|\bdb\.lock\(\)')


def strip(s):
    """去掉注释与字符串内容（保留长度与换行），免得里面的括号、字样干扰。"""
    out, i, n = [], 0, len(s)
    while i < n:
        c = s[i]
        if s.startswith('//', i):
            j = s.find('\n', i)
            j = n if j < 0 else j
            out.append(' ' * (j - i)); i = j
        elif s.startswith('/*', i):
            j = s.find('*/', i + 2)
            j = n if j < 0 else j + 2
            out.append(re.sub(r'[^\n]', ' ', s[i:j])); i = j
        elif c == 'r' and re.match(r'r#*"', s[i:i + 10]) and (i == 0 or not (s[i - 1].isalnum() or s[i - 1] == '_')):
            m = re.match(r'r(#*)"', s[i:])
            end = '"' + m.group(1)
            j = s.find(end, i + len(m.group(0)))
            j = n if j < 0 else j + len(end)
            out.append(re.sub(r'[^\n]', ' ', s[i:j])); i = j
        elif c == '"':
            j = i + 1
            while j < n and s[j] != '"':
                j += 2 if s[j] == '\\' else 1
            out.append('"' + re.sub(r'[^\n]', ' ', s[i + 1:j]) + '"'); i = j + 1
        elif c == "'" and re.match(r"'(\\.|[^\\'])'", s[i:i + 4]):
            m = re.match(r"'(\\.|[^\\'])'", s[i:i + 4])
            out.append(' ' * len(m.group(0))); i += len(m.group(0))
        else:
            out.append(c); i += 1
    return ''.join(out)


def allowed(code, start, pos):
    """pos 往外逐层找没闭合的 `(`，看它前面的调用名是不是放行的那几个。"""
    depth, i = 0, pos
    while i > start:
        i -= 1
        ch = code[i]
        if ch == ')':
            depth += 1
        elif ch == '(':
            if depth:
                depth -= 1
            else:
                name = re.search(r'([A-Za-z_][A-Za-z0-9_]*)\s*(::<[^>]*>)?\s*$', code[max(start, i - 80):i])
                if name and name.group(1) in OK_CALLS:
                    return True
    return False


def body_end(code, k):
    depth, j = 1, k
    while j < len(code) and depth:
        depth += {'{': 1, '}': -1}.get(code[j], 0)
        j += 1
    return j


def late_index():
    """R12：索引和统计要一起建、还得写明只给谁用，所以打开库以后才建的只在 store::LATE 里加一行，由 index_sql 拼出来。
    打开库时跑的 init_schema / init / open 里的不算（open 建完统一补统计）；和表写在同一段里一起建的也不算（空表没有统计）。"""
    bad, n = [], 0
    for d, _, fs in os.walk(SRC):
        for f in sorted(x for x in fs if x.endswith('.rs')):
            raw = open(os.path.join(d, f), encoding='utf-8').read()
            code = strip(raw)
            test = re.search(r'#\[cfg\(test\)\]\s*mod\s+\w+\s*\{', code)
            for m in re.finditer(r'CREATE (?:UNIQUE )?INDEX (?:IF NOT EXISTS )?\S+\s+ON\s+(\w+|\{\w+\})', raw[:test.start()] if test else raw):
                line = raw.count('\n', 0, m.start()) + 1
                text = raw.splitlines()[line - 1].strip()
                if text.startswith('//'):
                    continue
                n += 1
                fn = (re.findall(r'\bfn\s+(\w+)', code[:m.start()]) or [''])[-1]
                same = raw[len(code[:m.start()].rstrip()):m.start()]   # 同一段字符串里，这一句之前的部分
                if fn in ('init_schema', 'init') or (f, fn) == ('store.rs', 'index_sql') or (f, fn) == ('store.rs', 'open') or re.search(r'CREATE TABLE (?:IF NOT EXISTS )?' + re.escape(m.group(1)) + r'\b', same):
                    continue
                bad.append(f'  {f}:{line} {text[:110]}')
    print(f'R12 违规 {len(bad)} 处（打开库以后才建的索引，在 store::LATE 里加一行）：\n' + '\n'.join(bad) if bad else f'R12 通过：{n} 处建索引')
    return bad


def main():
    late = late_index()
    files = {}
    # src 下按能力分了目录：根目录、各分组目录、capture/wechat、api 里的 .rs 都算（更深的子模块目录照旧不扫）
    dirs = [''] + [d for d in sorted(os.listdir(SRC)) if os.path.isfile(os.path.join(SRC, d, 'mod.rs'))] + ['capture/wechat']
    paths = [(d, n) for d in dirs for n in sorted(os.listdir(os.path.join(SRC, d))) if n.endswith('.rs') and (n != 'mod.rs' or d == 'api')]
    for d, name in paths:
        if True:
            raw = open(os.path.join(SRC, d, name), encoding='utf-8').read()
            name = 'api.rs' if (d, name) == ('api', 'mod.rs') else ('api_' + name if d == 'api' else name)
            code = strip(raw)
            cut = code.find('#[cfg(test)]')
            files[name] = (raw, code if cut < 0 else code[:cut])
    # 碰库的同步函数：(模块, 函数名)。只算函数体里没包在阻塞写法里的取库（函数内部自己 spawn_blocking 的不算）
    touch = set()
    for name, (raw, code) in files.items():
        mod = name[:-3]
        for m in re.finditer(r'\bfn\s+(\w+)\s*(<[^>{]*>)?\s*\(([^)]*)\)[^{;]*\{', code):
            if re.search(r'\basync\s+(?:unsafe\s+)?$', code[max(0, m.start() - 16):m.start()]):
                continue
            prev = raw[:m.start()].rstrip().rsplit(chr(10), 1)[-1]
            if 'R1 例外' in prev:   # 函数上一行写明理由的例外（如代理热路径只用 try_db 不等锁），审查时看得见
                continue
            if not re.search(r'Shared|\bApp\b|Mutex<Connection>|AppHandle', m.group(3)):
                continue
            j = body_end(code, m.end())
            if any(not allowed(code, m.end(), d.start()) for d in DB.finditer(code, m.end(), j)):
                touch.add((mod, m.group(1)))
    names = sorted({n for _, n in touch} - {'main', 'new'})
    call = re.compile(r'(?<![\w.])((?:\w+::)*)(' + '|'.join(names) + r')\s*\(') if names else None
    def resolves(file_mod, prefix, fn):
        """调用落到哪个模块：crate::m:: / m:: 前缀看 m；没有前缀看本文件。std / tokio / futures 的不算"""
        parts = [x for x in prefix.split('::') if x and x not in ('crate', 'self', 'super')]
        if parts and parts[0] in ('std', 'tokio', 'futures', 'futures_util', 'serde_json', 'rusqlite'):
            return False
        mod = parts[-1] if parts else file_mod
        return (mod, fn) in touch
    bad, n_fn, n_db, n_call = [], 0, 0, 0
    for name, (raw, code) in files.items():
        for m in re.finditer(r'\basync\s+fn\s+\w+[^{;]*\{', code):
            n_fn += 1
            j = body_end(code, m.end())
            hits = [(d.start(), '') for d in DB.finditer(code, m.end(), j)]
            hits += [(c.start(2), c.group(2)) for c in call.finditer(code, m.end(), j) if resolves(name[:-3], c.group(1), c.group(2))] if call else []
            for pos, fn in hits:
                if fn:
                    n_call += 1
                else:
                    n_db += 1
                if not allowed(code, m.end(), pos):
                    line = code.count('\n', 0, pos) + 1
                    tag = f'（调用碰库的同步函数 {fn}）' if fn else ''
                    bad.append(f'{name}:{line}{tag}: {raw.splitlines()[line - 1].strip()[:100]}')
    if bad:
        print(f'R1 违规 {len(bad)} 处（异步函数里在异步线程上碰数据库）：')
        print('\n'.join('  ' + b for b in bad))
        sys.exit(1)
    if late:
        sys.exit(1)
    print(f'R1 通过：{n_fn} 个异步函数；{n_db} 处直接取库、{n_call} 处调用碰库的同步函数（共 {len(touch)} 个），都在阻塞线程里')


main()
