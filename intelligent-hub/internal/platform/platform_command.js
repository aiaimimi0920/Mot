// Pending text lives only in this page, never in localStorage or the URL.
const pendingCommands = new Map();

async function invokeSlot({slotId, providerSessionId}, lookup = false) {
  if (!authToken || !providerSessionId) return;
  const token = authToken;
  const input = document.getElementById('cmd-' + slotId);
  const command = input?.value.trim();
  let pending = pendingCommands.get(providerSessionId);
  if (lookup && !pending) return;
  if (!lookup) {
    if (!command) return showMsg('请输入伴玩指令', true);
    if (pending?.body.command === command) {
      // A second click / Enter after a lost response is never a fresh purchase.
      if (!pending.unknown) {
        lookup = true;
      } else {
        if (pending.busy || !window.confirm('服务商未查到上次请求。是否用原标识重试？如果之前未受理，将执行并按用量扣点。')) return;
        pending.unknown = false;
        input.value = '';
      }
    } else {
      if (pending && !window.confirm('上次指令尚无确定回执。确认改发新指令？这可能中断旧目标并产生新的扣费。')) return;
      const requestId = Array.from(crypto.getRandomValues(new Uint8Array(16)),
        byte => byte.toString(16).padStart(2, '0')).join('');
      pending = {body: {slot_id: slotId, provider_session_id: providerSessionId, command, request_id: requestId}};
      pendingCommands.set(providerSessionId, pending);
      input.value = '';
    }
  }
  if (pending.busy) return;
  pending.busy = true;
  const isCurrent = () => token === authToken && pendingCommands.get(providerSessionId) === pending;
  const out = document.getElementById('last-invoke-output');
  const t0 = Date.now();
  out.textContent = lookup ? '仅查询上次回执，不重新执行…' : '正在等待伴玩执行回执…';
  const poller = setInterval(() => { if (isCurrent()) refreshAll(); }, 750);
  try {
    const res = await api('/api/v1/games/invoke', {
      method: 'POST', body: JSON.stringify({...pending.body, receipt_only: lookup})
    });
    if (!isCurrent()) return;
    if (!res.ok || !res.result || res.request_id !== pending.body.request_id ||
        res.result.provider_session_id !== providerSessionId || (lookup && !res.replayed)) {
      throw new Error('无法核实指令回执');
    }
    out.textContent = JSON.stringify({
      request_id: res.request_id, replayed: res.replayed, elapsed_ms: Date.now() - t0,
      rounds_executed: res.result.rounds_executed, goal_status: res.result.goal_status,
      companion_reply: res.result.reply_text, intent: res.result.intent_summary,
      queue_id: res.result.queue_id, queue_state: res.result.queue_state,
      steps_count: (res.result.steps || []).length, steps: res.result.steps, usage: res.result.usage,
      charged_credits: res.billing_pending ? null : -(res.billing?.delta_credits ?? 0),
      balance_after: res.user?.credit_balance, billing_error: res.billing_error,
      suspension_pending: res.suspension_pending
    }, null, 2);
    if (!res.billing_pending) pendingCommands.delete(providerSessionId);
    updateHeaderUser(res.user);
  } catch (e) {
    if (!isCurrent()) return;
    const rejected = !lookup && [400, 401, 402, 403].includes(e.status);
    pending.unknown = lookup && e.status === 404 && e.message === 'command_unknown';
    if (rejected) pendingCommands.delete(providerSessionId);
    out.textContent = pending.unknown ? '未查到上次请求。核对后可重新输入同一指令，确认后用原标识重试。'
      : rejected ? '未受理：' + e.message
      : '尚未取得回执：' + e.message + '。请仅查回执并核对游戏与账单，不要重复下达。请求标识：' + pending.body.request_id;
    showMsg(out.textContent, true);
  } finally {
    pending.busy = false;
    clearInterval(poller);
    if (token === authToken) refreshAll();
  }
}
