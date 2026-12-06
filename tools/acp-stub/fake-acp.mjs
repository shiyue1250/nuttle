// 照 agentclientprotocol.com 写的替身 ACP agent（TC-AG-12）：stdio JSON-RPC，一行一条。
// 用法：设置「项目」→「添加自定义 AI」，命令 node、参数填本文件的绝对路径（用 / 分隔）。
// 说的话里带 write → 先要批准再写 demo.txt；slow → 慢慢分段说，可停；first → 说出这个会话的第一句（测接着干）；login → 回「要登录」(-32000)。
// 会话记录存在本文件旁的 fake_acp_sessions.json（测完删掉）。
import { createInterface } from 'node:readline';
import { writeFileSync, readFileSync, existsSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
if (process.argv.includes('--version')) { console.log('fake-acp 0.0.1'); process.exit(0); }
const DB = join(dirname(fileURLToPath(import.meta.url)), 'fake_acp_sessions.json');
const load = () => (existsSync(DB) ? JSON.parse(readFileSync(DB, 'utf8')) : {});
const save = (o) => writeFileSync(DB, JSON.stringify(o));
const out = (o) => process.stdout.write(JSON.stringify(o) + '\n');
const update = (sessionId, u) => out({ jsonrpc: '2.0', method: 'session/update', params: { sessionId, update: u } });
let nextReq = 100;
const waiting = new Map();
const ask = (params) => new Promise((ok) => { const id = nextReq++; waiting.set(id, ok); out({ jsonrpc: '2.0', id, method: 'session/request_permission', params }); });
const cancelled = new Set();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let cwd = process.cwd();

async function prompt(id, p) {
  const sid = p.sessionId, text = p.prompt.map((b) => b.text || '').join('');
  const db = load(); (db[sid] ||= []).push(text); save(db);
  const say = (mid, parts) => parts.forEach((t) => update(sid, { sessionUpdate: 'agent_message_chunk', messageId: mid, content: { type: 'text', text: t } }));
  if (text.includes('login')) return out({ jsonrpc: '2.0', id, error: { code: -32000, message: 'Authentication required' } });
  if (text.includes('write')) {
    update(sid, { sessionUpdate: 'tool_call', toolCallId: 't' + id, title: '写 demo.txt', kind: 'edit', status: 'pending' });
    const r = await ask({ sessionId: sid, toolCall: { toolCallId: 't' + id }, options: [
      { optionId: 'ok1', name: 'Allow once', kind: 'allow_once' }, { optionId: 'okA', name: 'Always', kind: 'allow_always' }, { optionId: 'no1', name: 'Reject', kind: 'reject_once' }] });
    const yes = r.outcome && r.outcome.outcome === 'selected' && r.outcome.optionId.startsWith('ok');
    if (yes) writeFileSync(join(cwd, 'demo.txt'), 'hi');
    update(sid, { sessionUpdate: 'tool_call_update', toolCallId: 't' + id, status: yes ? 'completed' : 'failed' });
    say('m' + id, yes ? ['好的，', '已写好'] : ['你拒绝了']);
    return out({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } });
  }
  if (text.includes('slow')) {
    for (let i = 0; i < 40; i++) {
      if (cancelled.has(sid)) { cancelled.delete(sid); return out({ jsonrpc: '2.0', id, result: { stopReason: 'cancelled' } }); }
      say('s' + id, [`第 ${i + 1} 段 `]);
      await sleep(250);
    }
    return out({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } });
  }
  if (text.includes('first')) { say('f' + id, [`你第一句是：${db[sid][0]}`]); return out({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } }); }
  say('e' + id, [`收到：${text}`]);
  out({ jsonrpc: '2.0', id, result: { stopReason: 'end_turn' } });
}

createInterface({ input: process.stdin }).on('line', async (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.id != null && !m.method) { const ok = waiting.get(m.id); waiting.delete(m.id); return ok && ok(m.result); }
  const p = m.params || {};
  switch (m.method) {
    case 'initialize': return out({ jsonrpc: '2.0', id: m.id, result: { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] } });
    case 'session/new': { cwd = p.cwd; const sid = 'sess-' + Date.now(); return out({ jsonrpc: '2.0', id: m.id, result: { sessionId: sid } }); }
    case 'session/load': {
      cwd = p.cwd;
      for (const t of load()[p.sessionId] || []) {
        update(p.sessionId, { sessionUpdate: 'user_message_chunk', content: { type: 'text', text: t } });
        update(p.sessionId, { sessionUpdate: 'agent_message_chunk', messageId: 'old', content: { type: 'text', text: 'OLD HISTORY' } });
      }
      return out({ jsonrpc: '2.0', id: m.id, result: {} });
    }
    case 'session/prompt': return prompt(m.id, p);
    case 'session/cancel': cancelled.add(p.sessionId); for (const [id, ok] of waiting) { waiting.delete(id); ok({ outcome: { outcome: 'cancelled' } }); } return;
    default: if (m.id != null) out({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'Method not found' } });
  }
});
