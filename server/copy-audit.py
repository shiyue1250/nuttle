"""文案盘点（DESIGN §16）：python server/copy-audit.py [--list]
扫 server/ui/ 里给用户看的中文（HTML 文字、L([中, 英]) 的中文、toast / askPop 文案），
标出口语词与长说明（> 30 字），按所在函数 / 区块汇总。改界面文案后跑一遍，数字只能降。"""
import os, re, sys, collections
rd = lambda f: open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ui', f), encoding='utf-8').read()   # 两端都能跑（Windows 的路径是反斜杠）
SRC = ''.join(map(rd, re.findall(r'^\s*"([^"]+)"', rd('parts.rs'), re.M)))
# §16 禁用：状态「还没」、指代「这个 / 这条 / 这家」、动作「点一下 / 点开 / 去看 / 看一眼」、语气词、破折号串解释、请 / 您、感叹号
BAD = ['还没', '这个', '这条', '这家', '这些', '一下', '试试', '就行', '多半', '顺手', '吧', '点开', '去看', '看一眼', '——', '请', '您', '！', '咱', '啦', '呢', '哦', '得去', '搞', '弄']
LONG = 30
code = SRC[SRC.index('<script>', SRC.index('</style>')):]
html = SRC[:SRC.index('<script>', SRC.index('</style>'))]
items = []
# 函数 / 区块名：往前找最近的 function xxx 或 id="xxx"
fn_at = [(m.start(), m.group(1)) for m in re.finditer(r'\n(?:async )?function (\w+)', code)]
def where(pos):
    name = 'top'
    for p, n in fn_at:
        if p > pos: break
        name = n
    return name
for m in re.finditer(r"(?:L\(\[|\b(?:W|tr)\()\s*['`]((?:[^'`\\]|\\.)*?)['`]", code):   # 三种写法：L([中, 英])、W(中, 英)、tr(中, 英)
    items.append((where(m.start()), m.group(1)))
for m in re.finditer(r"(?:toast|title:|msg:|placeholder:)\s*\(?\s*['`]([^'`]*[一-鿿][^'`]*)['`]", code):
    items.append((where(m.start()), m.group(1)))
for m in re.finditer(r'>([^<>{}]*[一-鿿][^<>{}]*)<', html):
    t = m.group(1).strip()
    if t:
        ids = re.findall(r'id="(\w+)"', html[:m.start()])
        items.append(('html#' + (ids[-1] if ids else '?'), t))
for m in re.finditer(r'>([^<>`$]*[一-鿿][^<>`$]*)<', code):   # 模板字符串里的固定文字
    t = m.group(1).strip()
    if t and not re.search(r"L\(\[", t):
        items.append((where(m.start()), t))
zh = lambda s: len(re.findall(r'[一-鿿]', s))
# 正则跨过代码里的 > 和 < 会抓到整段代码：带分号、箭头函数、`) {` 的不是文案（`${变量}` 是正常文案，不排除）
items = [(w, t) for w, t in items if not re.search(r';|=>|\)\s*\{', t)]
hit = lambda t: [b for b in BAD if b in (t.replace('申请', '').replace('请求', '').replace('邀请', '') if b == '请' else t)]
bad = [(w, t, hit(t)) for w, t in items if hit(t)]
long = [(w, t) for w, t in items if zh(t) > LONG]
by = collections.Counter(w for w, _ in long)
stop = [(w, t) for w, t in items if len(t) > 2 and t.endswith('。') and not re.search('[。？?]|^\\\\n', t[:-1])]   # 只有一句的不带句号（后面还接着拼一句的除外）
# 确认框的按钮写动作名（askOk 的第二个参数）：只写了问题的，按钮上就只剩「确定」
bare = lambda s: re.sub(r"'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`", "''", s).split(';')[0]   # 去掉引号里的字，只数写了几段文案
no_act = [(where(m.start()), code[m.end():m.end() + 90]) for m in re.finditer(r'askOk\(', code) if len(re.findall(r'\b[WL]\(', bare(code[m.end():m.end() + 1500]))) < 2]
no_act += [(where(m.start()), m.group()) for m in re.finditer(r"(?:\bok\s*:\s*|\['(?:yes|ok)',\s*)[LW]\(\[?'(?:确定|确认|继续|好的?|是)'", code)]   # 写了，但只写着「确认」「继续」
print(f'中文文案 {len(items)} 处｜口语词 {len(bad)} 处｜单句带句号 {len(stop)} 处｜长说明（>{LONG} 字）{len(long)} 处，共 {sum(zh(t) for _, t in long)} 字｜确认按钮没写动作名 {len(no_act)} 处')
for w, t in no_act: print('没写动作名', w, t)
print('长说明最多的位置：', ', '.join(f'{w} {n}' for w, n in by.most_common(15)))
if '--list' in sys.argv:
    for w, t, b in bad: print('口语', w, b, t[:90])
    for w, t in stop: print('句号', w, t[:90])
    for w, t in long: print('长', w, zh(t), t[:90])
