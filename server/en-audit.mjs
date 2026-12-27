// 英文对照检查：node server/en-audit.mjs
// 按 ui/js/lang.js 里 trLine 的规则（整行 → EN_RE 句式 → 按片段拼），找出界面上固定中文里翻不过去的。
// L([中, 英]) 自带英文，不查；采集来的数据不在源码里，也不查。改了界面文案后跑一遍，输出应为空。
import fs from 'fs';
import { fileURLToPath } from 'url';
import { page as src } from './ui-page.cjs';
const dir = fileURLToPath(new URL('.', import.meta.url));   // 两端都能跑（Windows 上 pathname 是 /F:/…）
globalThis.window = {};
eval(fs.readFileSync(dir + 'i18n-en.js', 'utf8'));
const EN = window.EN, EN_RE = window.EN_RE || [];
const CJK = /[一-鿿]/;
const at = src.indexOf('const SHELL_EN = '), SHELL = eval('(' + src.slice(at + 17, src.indexOf('\n};', at) + 2) + ')');   // 页面骨架初次渲染时整句替换的那张表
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
const html = src.slice(0, script).replace(/<!--[\s\S]*?-->/g, '').replace(/<(style|script)\b[^>]*>[\s\S]*?<\/\1>/g, '');   // script：演示用的 JSON 数据
const code = src.slice(script).replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, m => m.startsWith('//') && /['"`]/.test(m) ? '' : m.startsWith('/*') ? '' : '');
const miss = new Set();
// 本来就显示中文的（语言切换的「中」、Bot 头像「囤」）与数组字面量里的片段（[中, 英] 自带英文）
const IGNORE = new Set(['中', '中文', '囤']);   // 囤：Bot 头像的品牌字，中英界面都显示它
const add = (t, where) => { t = t.replace(/\s+/g, ' ').trim(); if (IGNORE.has(t) || /^'\)\]|shSvg\(/.test(t) || /', '[A-Za-z]/.test(t) || /\b[LW]\(/.test(t)) return; if (t && CJK.test(t) && !/\$\{/.test(t) && !ok(t)) miss.add(where + ' | ' + t); };
// 静态 HTML：文字与属性（data-tip 有 data-tip-en，不查；translate=no 的块不查）
for (const m of html.matchAll(/>([^<>]+)</g)) if (!SHELL[m[1].trim()]) add(m[1], 'html');
for (const m of html.matchAll(/\s(?:placeholder|title|aria-label)="([^"]*)"/g)) if (!SHELL[m[1].trim()]) add(m[1], 'html属性');
// 代码里没包 L() 的提示：toast / askPop / ask 的固定中文，模板里的固定文字
for (const m of code.matchAll(/(?:toast|textContent\s*=|title:|msg:|placeholder:|ok:)\s*\(?\s*'([^'\n]*[一-鿿][^'\n]*)'/g)) add(m[1].split('\\\\').join('\\'), 'js');
for (const m of code.matchAll(/>([^<>`${}]*[一-鿿][^<>`${}]*)</g)) add(m[1], 'js模板');
// 带变量的句子：不在 L / W / T 里的模板，按标签切开，变量当成数字，看翻不翻得过去
function loose(t) {
  const out = []; let inL = 0;
  const str = (j, q) => {
    let s = '';
    for (j++; j < t.length && t[j] !== q;) {
      if (t[j] === '\\') { s += t[j + 1]; j += 2; } else if (q === '`' && t.startsWith('${', j)) { s += '\u0001'; j = scan(j + 2, '}'); } else s += t[j++];
    }
    if (!inL && s.includes('\u0001')) out.push(s);
    return j + 1;
  };
  const scan = (j, end) => {
    for (let d = 0; j < t.length;) {
      const c = t[j], re = c === '/' && /[(,=:\[!&|?{};\n]\s*$/.test(t.slice(Math.max(0, j - 12), j)) && t.slice(j).match(/^\/(?![/*])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n[])+\//);
      if (t.startsWith('//', j)) { j = t.indexOf('\n', j); if (j < 0) return t.length; } else if (t.startsWith('/*', j)) j = t.indexOf('*/', j) + 2;
      else if (re) j += re[0].length;
      else if (/[LWT]/.test(c) && t[j + 1] === '(' && /[^\w$.]/.test(t[j - 1])) { inL++; j = scan(j + 2, ')'); inL--; }
      else if (/["'`]/.test(c)) j = str(j, c);
      else { if (/[{([]/.test(c)) d++; else if (/[})\]]/.test(c) && d-- === 0 && c === end) return j + 1; j++; }
    }
    return j;
  };
  scan(0);
  return out;
}
for (const s of loose(src.slice(script + 8))) for (const x of [...s.replace(/<!--[\s\S]*?-->/g, '').split(/<[^>]*>/), ...[...s.matchAll(/(?:title|aria-label|placeholder)="([^"]*)"/g)].map(m => m[1])])
  if (x.includes('\u0001') && !/\w\(/.test(x) && !ok(x.replace(/\u0001/g, '7'))) miss.add('带变量 | ' + x.replace(/\u0001/g, '◇').replace(/\s+/g, ' ').trim());
// 英文留空会退回中文：没有对应英文单位的，写 zu('件') 或给一个空格
for (const [f, t] of [['界面', src], ['live-report.js', fs.readFileSync(dir + 'live-report.js', 'utf8')]]) for (const [all] of t.matchAll(/\b[LWT]\(\[?'[^'\n]*[一-鿿][^'\n]*', *''\]?\)/g)) miss.add('英文留空 ' + f + ' | ' + all);
// 后端返回的报错（Err / err(StatusCode…) / ok_or / map_err 等里的中文）：要在 i18n-en-err.json 里有同一句，带 {…} 的占位一一对应
const ERR = JSON.parse(fs.readFileSync(dir + 'i18n-en-err.json', 'utf8')), rs = dir + '../src-tauri/src/';
for (const f of fs.readdirSync(rs, { recursive: true }).filter(f => f.endsWith('.rs') && !/tests?\.rs$|[\\/]tests[\\/]/.test(f))) {
  const code = fs.readFileSync(rs + f, 'utf8').split(/#\[cfg\(test\)\]\s*(?:pub )?mod /)[0].replace(/^\s*\/\/.*$/gm, '');
  for (const [, raw] of code.matchAll(/(?:\bErr\(|\bbad\(|\berr\(StatusCode::\w+,|\bfail\(StatusCode::\w+,|ok_or(?:_else)?\((?:\|\|)?|map_err\(\|[^|]*\|)\s*(?:&?format!\(\s*)?"((?:[^"\\]|\\[^])*)"/g)) {
    const s = raw.replace(/\\\r?\n\s*/g, '').replace(/\\"/g, '"').replace(/\\n/g, '\n').replace(/\\\\/g, '\\');
    if (CJK.test(s) && ERR[s] === undefined && !/ \/ [A-Z]/.test(s) && !ok(s.replace(/\{[^{},]*\}/g, '3'))) miss.add('报错 ' + f.replace(/\\/g, '/') + ' | ' + s);
  }
}
// 两个服务端回给界面的报错也查同一张表（源码在外层仓库，没有就不查）
for (const d of ['../../enterprise/server/', '../../worker/'].map(x => dir + x).filter(d => fs.existsSync(d))) for (const f of fs.readdirSync(d).filter(f => /\.m?js$/.test(f) && !/test|e2e|cli|preflight|release|demo-mcp|gsc/.test(f)))
  for (const l of fs.readFileSync(d + f, 'utf8').split('\n')) if (/\bfail\(|\berror\b ?[:(]|\bresult\(4|\bfailure ?[:=]/.test(l)) for (const [, , raw] of l.matchAll(/(?<!\b(?:L|say)\()(['`])((?:(?!\1)[^\\])*[一-鿿](?:(?!\1)[^\\])*)\1/g)) {
    const s = raw.replace(/\$\{[^{}]*\}/g, '{}'); if (ERR[s] === undefined && ERR[s + '{}'] === undefined && !/^<|[";]|登录未完成/.test(s) && !/textContent|\.innerHTML/.test(l)) miss.add('服务端报错 ' + f + ' | ' + s);
  }
// 存下来的失败原因嵌在返回里，读的时候没翻：显示时要写 esc(oneLang(x.err))
for (const [, x] of code.matchAll(/esc\(((?:[\w$]+(?:\?\.|\.))+(?:error|err|last_error|failure|fail))\b(?![\w(])/g)) miss.add('报错没过翻译 | ' + x);
for (const [zh, en] of Object.entries(ERR)) {
  const n = (zh.match(/\{[^{},]*\}/g) || []).length, used = new Set([...en.matchAll(/\$(\d+)/g)].map(m => +m[1]));
  if (used.size !== n || [...used].some(i => i < 1 || i > n)) miss.add('占位对不上 | ' + zh + ' → ' + en);
}
const out = [...miss].sort();
out.forEach(x => console.log(x));
console.error(`翻不过去 ${out.length} 处`);
process.exitCode = out.length ? 1 : 0;
