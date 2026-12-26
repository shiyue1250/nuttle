async function phPair(btn) {
  if (btn) btn.disabled = true;
  const r = await postJ('/api/phone/pair', {}).catch(e => { toast(e.message); return null; });
  if (btn) btn.disabled = false;
  if (r) phRender(await phLoad());
}
// 取消配对（83C）：失败写清是「取消没成功」、按钮必定恢复（原来重画 HTML 没变时 put 跳过，按钮一直禁用）
async function phPairCancel(btn) {
  btn.disabled = true;
  try { await postJ('/api/phone/pair/cancel', {}); } catch (e) { toast(L([`取消配对失败：${e.message}`, `Couldn’t cancel pairing: ${e.message}`])); }
  finally { btn.disabled = false; }
  phRender(await phLoad());
}
async function phRevoke(id, name, el) {
  if (await askPop(el, { title: L([`收回 ${name}？`, `Revoke ${name}?`]), msg: L(['该手机将立即断开，且无法再发送内容；其他手机不受影响', 'This phone is disconnected at once and can no longer send anything; other phones are not affected']), input: false, danger: true, ok: L(['收回', 'Revoke']) }) === null) return;
  await postJ('/api/phone/revoke', { id }).catch(e => toast(e.message));
  phRender(await phLoad());
}
async function ptPull(btn) {
  btn.disabled = true;
  const r = await postJ('/api/partners/pull', {}).catch(e => { toast(e.message); return null; });
  btn.disabled = false;
  if (!r) return;
  toast(r.new ? L([`${r.new} 条新需求，在「此刻」的「等你拍板」`, `${r.new} new request${r.new === 1 ? '' : 's'}, in Now › Needs you`]) : L(['没有新需求', 'No new requests']));
  if (r.new) loadHome();
}
