// node extension/content.test.js —— DOM 内嵌 JSON 抽取的最小自检，不碰浏览器。
const assert = require('node:assert');
const { extractEmbeddedJson } = require('./content.js');

const big = JSON.stringify({ items: Array.from({ length: 20 }, (_, i) => ({ id: i, name: 'item ' + i })) });

const got = extractEmbeddedJson([
  { type: 'application/json', id: '__NEXT_DATA__', text: big },                       // Next.js
  { type: 'application/ld+json', id: '', text: big },                                   // 结构化数据
  { type: 'a-state', id: '', text: big, stateKey: 'desktop-landing-image-data' },      // Amazon
  { type: '', id: '', text: 'window.__INITIAL_STATE__ = ' + big + ';' },               // 全局状态
  { type: '', id: '', text: 'var x = 1; function f(){}' },                              // 普通脚本，忽略
  { type: 'application/json', id: 'tiny', text: '{"ok":1}' },                            // 太短，忽略
  { type: 'application/json', id: 'bad', text: '{not json' + 'x'.repeat(200) },          // 坏 JSON，忽略
]);

assert.deepStrictEqual(got.map((g) => g.key),
  ['__NEXT_DATA__', 'ld+json', 'a-state:desktop-landing-image-data', '__INITIAL_STATE__']);
assert.strictEqual(got[3].body, big);
console.log('content.test.js ok:', got.length, 'blocks extracted');

// 小红书 __INITIAL_STATE__ 是带 undefined 的 JS 对象字面量：换成 null 后也要收；字符串里的不动
const { jsToJson } = require('./content.js');
assert.strictEqual(jsToJson('{"a":undefined,"b":[undefined],"s":"undefined","t":"x\\"undefined"}'),
  '{"a":null,"b":[null],"s":"undefined","t":"x\\"undefined"}');
assert.strictEqual(jsToJson('{"undefinedX":1}'), null);
assert.strictEqual(jsToJson('{"m":new Map([]),"n":new Map([["k",1]]),"s":new Set([1]),"t":"new Map(x)"}'),
  '{"m":[],"n":[["k",1]],"s":[1],"t":"new Map(x)"}');
const xhs = extractEmbeddedJson([{ type: '', id: '', text: 'window.__INITIAL_STATE__={"note":{"noteDetailMap":{"n1":{"note":{"noteId":"n1","title":"' + 'x'.repeat(120) + '"}}}},"user":undefined}' }]);
assert.strictEqual(xhs.length, 1);
assert.ok(xhs[0].body.includes('"user":null'));
// B站 视频页对象后面跟着一段 JS，也要取出对象；字符串里的括号不算
const bili = extractEmbeddedJson([{ type: '', id: '', text: 'window.__INITIAL_STATE__={"videoData":{"bvid":"BV1","title":"a}{b\\"c' + 'x'.repeat(120) + '"}};(function(){var s;(s=document.currentScript).parentNode.removeChild(s);}());' }]);
assert.strictEqual(bili.length, 1);
assert.strictEqual(JSON.parse(bili[0].body).videoData.bvid, 'BV1');
assert.ok(JSON.parse(bili[0].body).videoData.title.startsWith('a}{b"c'));
console.log('content.test.js ok: undefined -> null');
