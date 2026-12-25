// 把 server/ui/ 的分片按 parts.rs 的顺序拼成一页，检查脚本都从这里读（.mjs 与 .cjs 都能引）。
// 直接运行：node server/ui-page.cjs 12345 → 页面第 12345 行在哪个文件的第几行
const { readFileSync } = require('fs'), { join } = require('path');
const read = f => readFileSync(join(__dirname, 'ui', f), 'utf8');
const parts = [...read('parts.rs').matchAll(/^\s*"([^"]+)"/gm)].map(m => ({ name: m[1], text: read(m[1]) }));
const page = parts.map(p => p.text).join('');
function where(line) {
  for (const p of parts) { const n = p.text.split('\n').length - 1; if (line <= n) return `${p.name}:${line}`; line -= n; }
}
module.exports = { parts, page, where };
if (require.main === module) for (const n of process.argv.slice(2)) console.log(where(+n));
