// 英文对照检查：node server/en-audit.mjs
// 按 ui.html 里 trLine 的规则（整行 → EN_RE 句式 → 按片段拼），找出界面上固定中文里翻不过去的。
// L([中, 英]) 自带英文，不查；采集来的数据不在源码里，也不查。改了界面文案后跑一遍，输出应为空。
import fs from 'fs';
import { fileURLToPath } from 'url';
const dir = fileURLToPath(new URL('.', import.meta.url));   // 两端都能跑（Windows 上 pathname 是 /F:/…）
const src = fs.readFileSync(dir + 'ui.html', 'utf8');
globalThis.window = {};
eval(fs.readFileSync(dir + 'i18n-en.js', 'utf8'));
const EN = window.EN, EN_RE = window.EN_RE || [];
const CJK = /[一-鿿]/;
const KEYS = Object.keys(EN).sort((a, b) => b.length - a.length);
const PUNCT = [['，', ', '], ['。', '. '], ['：', ': '], ['；', '; '], ['（', ' ('], ['）', ') '], ['、', ', '], ['「', '“'], ['」', '”'], ['？', '?'], ['！', '!'], ['·', '·'], ['…', '…']];
function ok(s) {
  s = s.trim();
  if (!CJK.test(s) || EN[s] !== undefined || EN_RE.some(([re]) => re.test(s))) return true;
  let out = s;
  for (const k of KEYS) if (out.includes(k)) out = out.split(k).join(' ' + EN[k] + ' ');
  for (const [a, b] of PUNCT) out = out.split(a).join(b);
  return !CJK.test(out);
}
const style = src.indexOf('</style>'), script = src.indexOf('<script>', style);
const html = src.slice(0, script).replace(/<!--[\s\S]*?-->/g, '').replace(/<style>[\s\S]*?<\/style>/g, '');
const code = src.slice(script).replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, m => m.startsWith('//') && /['"`]/.test(m) ? '' : m.startsWith('/*') ? '' : '');
const miss = new Set();
// 本来就显示中文的（语言切换的「中」、Bot 头像「囤」）与数组字面量里的片段（[中, 英] 自带英文）
const IGNORE = new Set(['中', '囤']);   // 囤：Bot 头像的品牌字，中英界面都显示它
const add = (t, where) => { t = t.replace(/\s+/g, ' ').trim(); if (IGNORE.has(t) || /^'\)\]|shSvg\(/.test(t) || /', '[A-Za-z]/.test(t)) return; if (t && CJK.test(t) && !/\$\{/.test(t) && !ok(t)) miss.add(where + ' | ' + t); };
// 静态 HTML：文字与属性（data-tip 有 data-tip-en，不查；translate=no 的块不查）
for (const m of html.matchAll(/>([^<>]+)</g)) add(m[1], 'html');
for (const m of html.matchAll(/\s(?:placeholder|title|aria-label)="([^"]*)"/g)) add(m[1], 'html属性');
// 代码里没包 L() 的提示：toast / askPop / ask 的固定中文，模板里的固定文字
for (const m of code.matchAll(/(?:toast|textContent\s*=|title:|msg:|placeholder:|ok:)\s*\(?\s*'([^'\n]*[一-鿿][^'\n]*)'/g)) add(m[1].split('\\\\').join('\\'), 'js');
for (const m of code.matchAll(/>([^<>`${}]*[一-鿿][^<>`${}]*)</g)) add(m[1], 'js模板');
const out = [...miss].sort();
out.forEach(x => console.log(x));
console.error(`翻不过去 ${out.length} 处`);
process.exitCode = out.length ? 1 : 0;
