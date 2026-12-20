package platform

const platformHTMLTemplate = `<!DOCTYPE html>
<html lang="zh-CN" data-mode="__PLATFORM_MODE__">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Mot 本地商业化伴玩聚合平台 (G2A V0.0.1)</title>
<style>
  html[data-mode="session"] .general-only { display:none }
  :root {
    --bg: #EBF1F8;
    --card: #FFFFFF;
    --border: #CBD5E1;
    --text: #0F172A;
    --muted: #475569;
    --primary: #2563EB;
    --primary-hover: #1D4ED8;
    --ok: #15803D;
    --warn: #B45309;
    --danger: #B91C1C;
    --chip-bg: #E0F2FE;
    --chip-fg: #0369A1;
  }
  * { box-sizing: border-box; }
  body { margin: 0; font-family: system-ui, -apple-system, "Segoe UI", sans-serif; background: var(--bg); color: var(--text); line-height: 1.5; }
  header { background: #FFFFFF; border-bottom: 1px solid var(--border); padding: 14px 24px; display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 12px; }
  header h1 { margin: 0; font-size: 18px; display: flex; align-items: center; gap: 10px; }
  .pill { font-size: 12px; padding: 3px 10px; border-radius: 999px; background: var(--chip-bg); color: var(--chip-fg); font-weight: 600; }
  .pill.balance { background: #DCFCE7; color: #166534; font-size: 13px; }
  main { max-width: 1240px; margin: 0 auto; padding: 20px 24px; }
  .auth-wrap { max-width: 440px; margin: 48px auto; background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 24px; box-shadow: 0 4px 16px rgba(15, 23, 42, 0.05); }
  .grid-2 { display: grid; grid-template-columns: repeat(auto-fit, minmax(520px, 1fr)); gap: 18px; margin-bottom: 18px; }
  .card { background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 18px 20px; box-shadow: 0 2px 8px rgba(15, 23, 42, 0.03); margin-bottom: 18px; }
  .card h2 { margin: 0 0 14px 0; font-size: 16px; display: flex; justify-content: space-between; align-items: center; }
  label { display: block; font-size: 13px; font-weight: 600; margin: 10px 0 4px; color: var(--muted); }
  input, select { width: 100%; padding: 8px 10px; border: 1px solid var(--border); border-radius: 8px; font-size: 13px; background: #F8FAFC; color: var(--text); }
  button { cursor: pointer; border: none; border-radius: 8px; padding: 8px 14px; font-size: 13px; font-weight: 600; background: var(--primary); color: #FFF; }
  button:hover { background: var(--primary-hover); }
  button.secondary { background: #E2E8F0; color: #1E293B; }
  button.secondary:hover { background: #CBD5E1; }
  button.ok { background: var(--ok); }
  button.danger { background: var(--danger); }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { text-align: left; padding: 8px 6px; border-bottom: 1px solid #E2E8F0; vertical-align: top; }
  th { color: var(--muted); font-weight: 600; }
  code, pre { font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 12px; }
  pre { background: #F1F5F9; padding: 10px; border-radius: 8px; overflow-x: auto; margin: 6px 0; max-height: 180px; }
  .msg { padding: 10px 12px; border-radius: 8px; font-size: 13px; margin-bottom: 12px; display: none; }
  .msg.err { display: block; background: #FEE2E2; color: #991B1B; border: 1px solid #FCA5A5; }
  .msg.ok { display: block; background: #DCFCE7; color: #166534; border: 1px solid #86EFAC; }
  .slot-box { border: 1px solid var(--border); border-radius: 10px; padding: 14px; margin-bottom: 12px; background: #F8FAFC; }
</style>
</head>
<body>
<header>
  <h1>Mot 本地商业化伴玩聚合平台 <span class="pill">AI 伴玩网关 · V0.0.1</span></h1>
  <div class="row" id="header-info">
    <span style="font-size:12px;color:var(--muted)">插件汇总端点: <code>__ORIGIN_ADDR__</code> ｜ 核心回调: <code>__CORE_ADDR__</code></span>
    <span id="user-bar" style="display:none" class="row">
      <span class="pill" id="user-name"></span>
      <span class="pill balance" id="user-credits"></span>
      <button class="ok general-only" onclick="topUp()">兑换凭证</button>
      <button class="secondary" onclick="logout()">退出登录</button>
    </span>
  </div>
</header>

<main>
  <div id="global-msg" class="msg"></div>

  <div id="auth-view" class="auth-wrap">
    <h2 id="auth-title" style="margin-top:0">账户登录 / 注册</h2>
    <p id="auth-note"></p>
    <p style="font-size:13px;color:var(--muted)">登录后可接入多家服务商伴玩智能体端点，统一汇总本地游戏信息并按实际调用与 Token 计费。</p>
    <label>用户名</label>
    <input id="auth-user" placeholder="例如 player01" autocomplete="username">
    <label>密码（至少 6 位）</label>
    <input id="auth-pass" type="password" placeholder="••••••" autocomplete="current-password">
    <button id="retry-logout" class="secondary" hidden onclick="retryLogout()">重试保存注销</button>
    <label>显示昵称（注册时可选）</label>
    <input id="auth-disp" placeholder="资深玩家">
    <div class="row" style="margin-top:16px">
      <button onclick="doAuth('login')">登录平台</button>
      <button class="secondary general-only" onclick="doAuth('register')">注册新账户（赠体验额度）</button>
    </div>
  </div>

  <div id="app-view" style="display:none">
    <section class="card" id="pending-card" style="display:none">
      <h2>待玩家确认的伴玩敏感操作队列</h2>
      <div id="pending-queues"></div>
    </section>

    <div class="grid-2">
      <section class="card">
        <h2>
          <span>1. 本地游戏信息汇总 & 伴玩路由控制台</span>
          <button class="secondary" onclick="refreshAll()">刷新状态</button>
        </h2>
        <div id="slots-container" style="font-size:13px;color:var(--muted)">暂无引擎插件上报游戏槽位。</div>
      </section>

      <section class="card">
        <h2>2. 服务商伴玩智能体目录（聚合端点管理）</h2>
        <div id="providers-list" style="margin-bottom:14px"></div>
        <p id="management-note">添加服务商、更改费率与本机语音设置需设备管理账户。启动时以 MOT_PLATFORM_OPERATOR_USER_ID 指定账户 ID 后，请退出再登录。</p>
        <div id="management-controls" hidden>
        <details class="general-only">
          <summary style="cursor:pointer;font-size:13px;font-weight:600;color:var(--primary)">+ 添加 / 更新服务商伴玩智能体端点</summary>
          <div style="margin-top:10px">
            <label>服务商端点 URL（本地或云端）</label>
            <input id="prov-url" placeholder="http://127.0.0.1:19400">
            <label>服务商访问密钥 API Key（可选）</label>
            <input id="prov-key" type="password" placeholder="Bearer API Key">
            <div class="row">
              <div style="flex:1">
                <label>单次基础费率（点/次）</label>
                <input id="prov-base-rate" type="number" value="2">
              </div>
              <div style="flex:1">
                <label>千 Token 费率（点/1K）</label>
                <input id="prov-tok-rate" type="number" value="5">
              </div>
            </div>
            <label style="display:flex;align-items:center;gap:6px;margin-top:10px">
              <input id="prov-insecure" type="checkbox" style="width:auto"> 允许局域网非 HTTPS 调试端点
            </label>
            <button style="margin-top:10px" onclick="addProvider()">探测并接入服务商</button>
          </div>
        </details>

        <details id="ai-config-details" style="margin-top:12px" open>
          <summary style="cursor:pointer;font-size:13px;font-weight:600;color:var(--primary)">⚙️ 配置服务商后置 AI 推理服务（组件 6 · 伴玩智能体 100% 规则中立，由此接入大模型）</summary>
          <div style="margin-top:10px">
            <label>目标伴玩服务商</label>
            <select id="ai-prov-id"></select>
            <label>后置 AI 端点 Base URL（支持 OpenAI /v1/chat/completions 与 /v1/responses）</label>
            <input id="ai-base-url" placeholder="http://127.0.0.1:4200/v1" value="http://127.0.0.1:4200/v1">
            <div class="row">
              <div style="flex:1">
                <label>推理模型名称 (Model，如 gpt-6.2-sol / gpt-oss-120b)</label>
                <input id="ai-model" placeholder="gpt-6.2-sol" value="gpt-6.2-sol">
              </div>
              <div style="width:210px">
                <label>协议风格 (API Style)</label>
                <select id="ai-style">
                  <option value="auto">auto（自动适配 Chat / Responses）</option>
                  <option value="chat_completions">chat_completions</option>
                  <option value="responses">responses</option>
                </select>
              </div>
            </div>
            <div class="row">
              <div style="flex:1">
                <label>后置 AI API Key（留空可保持已保存密钥）</label>
                <input id="ai-api-key" type="password" placeholder="粘贴后置 AI 服务的 Bearer API Key">
              </div>
              <div style="width:160px">
                <label>请求档位</label>
                <select id="ai-profile">
                  <option value="minimal">minimal（通用兼容）</option>
                  <option value="standard">standard（JSON Mode）</option>
                </select>
              </div>
            </div>
            <div class="row" style="margin-top:10px">
              <button onclick="saveProviderAI(true)">保存并探测连通性</button>
              <button class="secondary" onclick="saveProviderAI(false)">直接保存配置</button>
            </div>
          </div>
        </details>

        <details id="voice-config-details" style="margin-top:12px" open>
          <summary style="cursor:pointer;font-size:13px;font-weight:600;color:var(--primary)">🎙️ 配置伴玩语音模式（方案 A · 云端 STT/TTS 可配 + 本地 Sherpa-ONNX / 系统语音零配置双兜底）</summary>
          <div style="margin-top:10px">
            <div id="voice-status-banner" style="padding:8px 10px;border-radius:8px;background:#F1F5F9;font-size:12px;margin-bottom:8px">正在探测本地语音引擎 <code>mot-voiced (127.0.0.1:19450)</code>…</div>
            <div class="row">
              <div style="flex:1">
                <label>本局收音模式（游戏断开后自动关闭，重新连接需再次授权）</label>
                <select id="voice-interaction-mode">
                  <option value="">保持当前收音模式</option>
                  <option value="dual_active" disabled>自由麦 + 按住说话（自动检测语音，可打断播报）</option>
                  <option value="push_to_talk_only" disabled>仅按住说话（设备保持开启，保留 160 ms 预录）</option>
                  <option value="off">关闭麦克风收音</option>
                </select>
              </div>
              <div style="width:180px">
                <label>伴玩语音播报 (TTS)</label>
                <select id="voice-tts-enabled">
                  <option value="true">开启实时口语播报</option>
                  <option value="false">静音（仅文字字幕）</option>
                </select>
              </div>
            </div>
            <div class="row">
              <div style="flex:1">
                <label>ASR 语音识别路由</label>
                <select id="voice-asr-provider">
                  <option value="auto">auto（优先云端配置，未配/异常自动兜底本地 Sherpa-ONNX）</option>
                  <option value="local">local（强制本地 Sherpa-ONNX 离线流式识别）</option>
                  <option value="cloud">cloud（强制云端 OpenAI STT 端点）</option>
                </select>
              </div>
              <div style="flex:1">
                <label>TTS 语音合成路由</label>
                <select id="voice-tts-provider">
                  <option value="auto">auto（优先云端配置，未配/异常自动兜底本地常驻低延迟语音）</option>
                  <option value="local">local（强制本地常驻低延迟系统语音）</option>
                  <option value="cloud">cloud（强制云端 OpenAI /audio/speech）</option>
                </select>
              </div>
            </div>
            <div class="row">
              <div style="flex:1">
                <label>可选云端 STT Base URL（留空即使用本地 Sherpa-ONNX 零配置识别）</label>
                <input id="voice-stt-url" placeholder="例如 https://api.openai.com/v1">
              </div>
              <div style="width:155px">
                <label>云端 STT Model</label>
                <input id="voice-stt-model" placeholder="whisper-1" value="whisper-1">
              </div>
              <div style="width:165px">
                <label>云端 STT API Key</label>
                <input id="voice-stt-key" type="password" placeholder="留空保留原密钥" autocomplete="off">
                <label><input id="voice-stt-clear" type="checkbox" style="width:auto"> 清除 STT 密钥</label>
              </div>
            </div>
            <div class="row">
              <div style="flex:1">
                <label>可选云端 TTS Base URL（留空即使用本地常驻低延迟语音）</label>
                <input id="voice-tts-url" placeholder="例如 https://api.openai.com/v1">
              </div>
              <div style="width:155px">
                <label>云端 TTS Model / 音色</label>
                <input id="voice-tts-model" placeholder="gpt-4o-mini-tts" value="gpt-4o-mini-tts">
              </div>
              <div style="width:165px">
                <label>云端 TTS API Key</label>
                <input id="voice-tts-key" type="password" placeholder="留空保留原密钥" autocomplete="off">
                <label><input id="voice-tts-clear" type="checkbox" style="width:auto"> 清除 TTS 密钥</label>
              </div>
            </div>
            <div class="row" style="margin-top:10px">
              <button onclick="saveVoiceConfig()">保存语音模式配置</button>
              <button class="secondary" onclick="disableVoiceInput()">立即关麦</button>
              <button class="secondary" onclick="refreshVoiceStatus(true)">刷新语音引擎状态</button>
            </div>
          </div>
        </details>
        </div>
      </section>
    </div>

    <section class="card">
      <h2>
        <span>3. 最近一次伴玩双向交互结果</span>
      </h2>
      <pre id="last-invoke-output">等待触发伴玩服务请求…</pre>
    </section>

    <section class="card">
      <h2>
        <span>4. 账户计费与消费流水账单</span>
        <div class="row">
          <span id="credit-account"></span>
          <button class="ok general-only" onclick="topUp()">兑换充值凭证</button>
        </div>
      </h2>
      <div id="ledger-table"></div>
    </section>
  </div>
</main>

<script>
const desktopMode = document.documentElement.dataset.mode;
let authToken = desktopMode ? '' : localStorage.getItem('mot_platform_token') || '';
if (desktopMode) {
  document.getElementById('auth-title').textContent = desktopMode === 'setup' ? '创建或查询本机账户' : '登录本次指定的设备管理账户';
  document.getElementById('auth-note').textContent = desktopMode === 'setup' ? '登录或注册后可查看账户 ID。此模式不会启动游戏或语音。' : '登录后请手动绑定游戏槽位，使用伴玩将消耗试用点数。';
}
let cachedProviders = [];
let voiceConfigHydrated = false;
let operator = false;
let failedLogout = '';

/* VOICE_SETTINGS */

function showMsg(text, isErr) {
  const el = document.getElementById('global-msg');
  el.textContent = text;
  el.className = isErr ? 'msg err' : 'msg ok';
  setTimeout(() => { el.className = 'msg'; }, 5000);
}

async function api(path, opts = {}) {
  const token = authToken;
  const headers = Object.assign({ 'Content-Type': 'application/json' }, opts.headers || {});
  if (authToken) headers['Authorization'] = 'Bearer ' + authToken;
  const resp = await fetch(path, Object.assign({}, opts, { headers }));
  const data = await resp.json().catch(() => ({ ok: false, error: 'Invalid JSON' }));
  if (token !== authToken) throw new Error('账户已切换，已忽略旧回执');
  if (!resp.ok || data.ok === false) {
    throw Object.assign(new Error(data.error || ('HTTP ' + resp.status)), {status: resp.status});
  }
  return data;
}

async function doAuth(kind) {
  try {
    if (failedLogout) return showMsg('请先重试保存注销', true);
    const username = document.getElementById('auth-user').value;
    const password = document.getElementById('auth-pass').value;
    const display_name = document.getElementById('auth-disp').value;
    const res = await api('/api/v1/auth/' + kind, {
      method: 'POST',
      body: JSON.stringify({ username, password, display_name })
    });
    document.getElementById('auth-pass').value = '';
    if (desktopMode === 'setup') {
      document.getElementById('auth-note').textContent = '账户 ID：' + res.user.user_id + '。请关闭设置进程，使用 --operator 和该 ID 重新启动。';
      return;
    }
    if (desktopMode && !res.operator) return showMsg('请使用本次启动指定的管理账户', true);
    authToken = res.token;
    if (res.operator) localStorage.removeItem('mot_platform_token');
    else localStorage.setItem('mot_platform_token', authToken);
    enterApp(res.user, res.operator);
  } catch (e) {
    showMsg(e.message, true);
  }
}

async function logout() {
  if (!authToken) return;
  failedLogout = authToken;
  authToken = '';
  operator = false;
  voiceConfigHydrated = false;
  bindVoiceController(null);
  voiceRefresh++;
  document.getElementById('voice-interaction-mode').value = '';
  clearVoiceSecrets();
  cachedProviders = [];
  pendingCommands.clear();
  for (const id of ['slots-container','ledger-table','pending-queues','providers-list','ai-prov-id','voice-status-banner','credit-account','user-name','user-credits']) {
    document.getElementById(id).replaceChildren();
  }
  document.getElementById('management-controls').hidden = true;
  for (const el of document.querySelectorAll('#management-controls input')) {
    el.value = el.defaultValue;
    el.checked = el.defaultChecked;
  }
  document.getElementById('last-invoke-output').textContent = '等待触发伴玩服务请求…';
  localStorage.removeItem('mot_platform_token');
  document.getElementById('auth-view').style.display = 'block';
  document.getElementById('app-view').style.display = 'none';
  document.getElementById('user-bar').style.display = 'none';
  await retryLogout();
}

async function retryLogout() {
  const token = failedLogout;
  if (!token) return;
  try {
    await api('/api/v1/auth/logout', { method: 'POST', headers: { Authorization: 'Bearer ' + token } });
    if (token === failedLogout) failedLogout = '';
  } catch (e) {
    if (token === failedLogout) showMsg('本地已退出，但尚未确认服务端注销，请在重启前重试：' + e.message, true);
  }
  document.getElementById('retry-logout').hidden = !failedLogout;
}

function updateHeaderUser(u) {
  if (!u) return;
  document.getElementById('user-bar').style.display = 'flex';
  document.getElementById('user-name').textContent = u.display_name + ' (@' + u.username + ')';
  document.getElementById('credit-account').textContent = '账户 ID：' + u.user_id;
  document.getElementById('user-credits').textContent = '余额: ' + u.credit_balance + ' 点 (累计消费 ' + u.total_consumed + ' 点)';
}

function enterApp(user, canManage) {
  operator = canManage === true;
  document.getElementById('management-controls').hidden = !operator;
  document.getElementById('management-note').hidden = operator;
  document.getElementById('auth-view').style.display = 'none';
  document.getElementById('app-view').style.display = 'block';
  updateHeaderUser(user);
  refreshAll();
}

async function topUp() {
  const voucher = window.prompt('请输入签发给当前账户的充值凭证')?.trim();
  if (!voucher) return;
  try {
    const res = await api('/api/v1/billing/topup', {
      method: 'POST',
      body: JSON.stringify({ voucher })
    });
    updateHeaderUser(res.user);
    showMsg((res.replayed ? '凭证已兑换，未重复入账' : '充值成功：+' + res.entry.delta_credits + ' 点') + '，当前余额 ' + res.user.credit_balance + ' 点', false);
    refreshAll();
  } catch (e) {
    showMsg(e.message, true);
  }
}

async function addProvider() {
  try {
    const base_url = document.getElementById('prov-url').value;
    const api_key = document.getElementById('prov-key').value;
    const base_credits_per_call = parseInt(document.getElementById('prov-base-rate').value || '2', 10);
    const credits_per_1k_tokens = parseInt(document.getElementById('prov-tok-rate').value || '5', 10);
    const allow_insecure_http = document.getElementById('prov-insecure').checked;
    const res = await api('/api/v1/providers', {
      method: 'POST',
      body: JSON.stringify({ base_url, api_key, base_credits_per_call, credits_per_1k_tokens, allow_insecure_http })
    });
    document.getElementById('prov-key').value = '';
    showMsg('已接入服务商：' + res.provider.name + ' (' + res.provider.provider_id + ')', false);
    refreshAll();
  } catch (e) {
    showMsg(e.message, true);
  }
}

async function saveProviderAI(verifyConn) {
  try {
    const provider_id = document.getElementById('ai-prov-id').value;
    const base_url = document.getElementById('ai-base-url').value.trim();
    const model = document.getElementById('ai-model').value.trim();
    const api_key = document.getElementById('ai-api-key').value;
    const api_style = document.getElementById('ai-style').value;
    const request_profile = document.getElementById('ai-profile').value;
    const res = await api('/api/v1/providers/config-ai', {
      method: 'POST',
      body: JSON.stringify({
        provider_id,
        base_url,
        model,
        api_key,
        keep_existing_key: api_key === '',
        planner_mode: 'llm',
        api_style,
        request_profile,
        verify: !!verifyConn,
        clear: false
      })
    });
    document.getElementById('ai-api-key').value = '';
    showMsg('已成功启用服务商后置 AI：' + (res.info.ai_model || model) + ' @ ' + (res.info.ai_base_url || base_url), false);
    refreshAll();
  } catch (e) {
    showMsg('后置 AI 配置或连通性校验失败：' + e.message, true);
  }
}

async function bindSlot(slotId, proactive = false) {
  const sel = document.getElementById('sel-' + slotId);
  if (!sel || !sel.value) { showMsg('请先添加并选择伴玩服务商', true); return; }
  if (proactive && !window.confirm('开启后，重要游戏事件可在没有玩家指令时调用模型和执行伴玩动作，按实际用量扣点。确认开启？')) return;
  try {
    await api('/api/v1/games/bind', {
      method: 'POST',
      body: JSON.stringify({ slot_id: slotId, provider_id: sel.value, allow_proactive: proactive })
    });
    showMsg('槽位 ' + slotId + ' 已与服务商建立双向伴玩会话', false);
    refreshAll();
  } catch (e) {
    showMsg(e.message, true);
  }
}

async function unbindSlot(slotId) {
  try {
    await api('/api/v1/games/unbind', {
      method: 'POST',
      body: JSON.stringify({ slot_id: slotId })
    });
    showMsg('已断开槽位 ' + slotId + ' 的伴玩会话', false);
    refreshAll();
  } catch (e) {
    showMsg(e.message, true);
  }
}

/* PAID_COMMANDS */

async function decideQueue(sessionId, queueId, queueDigest, fingerprint, approved) {
  try {
    await api('/api/v1/games/decide-queue', {
      method: 'POST',
      body: JSON.stringify({ session_id: sessionId, queue_id: queueId, queue_digest: queueDigest, fingerprint, approved })
    });
    refreshAll();
  } catch (e) {
    showMsg(e.message, true);
  }
}

function esc(s) {
  return String(s == null ? '' : s).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}

document.getElementById('pending-queues').addEventListener('click', event => {
  const btn = event.target.closest('button[data-decision]');
  if (!btn) return;
  const {sessionId, queueId, queueDigest, fingerprint} = btn.closest('[data-queue-id]').dataset;
  decideQueue(sessionId, queueId, queueDigest, fingerprint, btn.dataset.decision === 'approve');
});
const slotsContainer = document.getElementById('slots-container');
slotsContainer.addEventListener('click', event => {
  const btn = event.target.closest('button[data-action]');
  if (!btn) return;
  const slot = btn.closest('[data-slot-id]').dataset.slotId;
  if (btn.dataset.action === 'bind') bindSlot(slot);
  if (btn.dataset.action === 'proactive') bindSlot(slot, true);
  if (btn.dataset.action === 'unbind') unbindSlot(slot);
  if (btn.dataset.action === 'invoke' || btn.dataset.action === 'receipt') {
    invokeSlot(btn.closest('[data-slot-id]').dataset, btn.dataset.action === 'receipt');
  }
});
slotsContainer.addEventListener('keydown', event => {
  if (event.key === 'Enter' && !event.isComposing && event.target.matches('input[data-slot-command]')) {
    event.preventDefault();
    invokeSlot(event.target.closest('[data-slot-id]').dataset);
  }
});

let refreshGeneration = 0;
async function refreshAll() {
  if (!authToken) return;
  const tokenAtStart = authToken;
  const generation = ++refreshGeneration;
  try {
    const [provRes, gameRes, billRes] = await Promise.all([
      api('/api/v1/providers'),
      api('/api/v1/games/summary'),
      api('/api/v1/billing/ledger')
    ]);
    if (generation !== refreshGeneration || authToken !== tokenAtStart) return;
    cachedProviders = provRes.providers || [];
    updateHeaderUser(billRes.user);
    refreshVoiceStatus(false);

    // Providers table
    if (cachedProviders.length === 0) {
      document.getElementById('providers-list').innerHTML = '<div style="font-size:13px;color:var(--muted)">尚未添加伴玩服务商端点，请在下方展开添加。</div>';
    } else {
      let html = '<table><thead><tr><th>服务商</th><th>端点</th><th>模型/模式</th><th>费率</th></tr></thead><tbody>';
      for (const p of cachedProviders) {
        const modelInfo = p.ai_configured
          ? ('🟢 后置 AI: ' + (p.ai_model || '已配置'))
          : '⚠️ 待配置后置 AI (零规则中立模式)';
        html += '<tr><td><strong>' + esc(p.name) + '</strong><br><code>' + esc(p.provider_id) + '</code></td>'
          + '<td><code>' + esc(p.base_url) + '</code><br><span class="pill">' + (p.online ? '在线' : '离线') + '</span></td>'
          + '<td>' + esc(modelInfo) + '</td>'
          + '<td>' + p.base_credits_per_call + ' 点/次<br>+' + p.credits_per_1k_tokens + ' 点/1K tok</td></tr>';
      }
      html += '</tbody></table>';
      document.getElementById('providers-list').innerHTML = html;
      const aiSel = document.getElementById('ai-prov-id');
      if (aiSel) {
        const curVal = aiSel.value;
        aiSel.innerHTML = cachedProviders.map(p => '<option value="' + esc(p.provider_id) + '"' + (p.provider_id === curVal ? ' selected' : '') + '>' + esc(p.name) + ' (' + esc(p.provider_id) + ')</option>').join('');
      }
    }

    // Pending queue confirmations
    const qPrompts = (gameRes.pending && gameRes.pending.queue_prompts) || [];
    const pCard = document.getElementById('pending-card');
    if (qPrompts.length > 0) {
      pCard.style.display = 'block';
      document.getElementById('pending-queues').innerHTML = qPrompts.map(q =>
        '<div class="slot-box" data-session-id="' + esc(q.session_id) + '" data-queue-id="' + esc(q.queue_id)
        + '" data-queue-digest="' + esc(q.queue_digest) + '" data-fingerprint="' + esc(q.fingerprint)
        + '"><strong>队列 ' + esc(q.queue_id) + '</strong>：' + esc(q.intent_summary)
        + '<pre>' + esc(JSON.stringify(q.steps, null, 2)) + '</pre>'
        + '<div class="row">'
        + '<button class="ok" data-decision="approve">批准执行</button>'
        + '<button class="danger" data-decision="reject">拒绝</button>'
        + '</div></div>'
      ).join('');
    } else {
      pCard.style.display = 'none';
      document.getElementById('pending-queues').replaceChildren();
    }

    // Game slots (preserve typed command inputs & focus across live polling!)
    const savedCmdInputs = {};
    const savedProviderSelects = {};
    const activeId = document.activeElement ? document.activeElement.id : '';
    const activeSelStart = (document.activeElement && typeof document.activeElement.selectionStart === 'number')
      ? document.activeElement.selectionStart : null;
    for (const el of document.querySelectorAll('input[id^="cmd-"]')) {
      savedCmdInputs[el.id] = el.value;
    }
    for (const el of document.querySelectorAll('select[id^="sel-"]')) {
      savedProviderSelects[el.id] = el.value;
    }

    const bindingsBySlot = Object.create(null);
    for (const b of (gameRes.bindings || [])) bindingsBySlot[b.slot_id] = b;
    for (const [session, pending] of pendingCommands) {
      if (bindingsBySlot[pending.body.slot_id]?.provider_session_id !== session) pendingCommands.delete(session);
    }
    const slots = gameRes.slots || [];
    if (slots.length === 0) {
      document.getElementById('slots-container').innerHTML = '暂无游戏接入。引擎插件向 <code>' + esc(gameRes.origin_addr) + '</code> 发送数据后将在此自动标准化汇总。';
    } else {
      document.getElementById('slots-container').innerHTML = slots.map(sl => {
        const b = bindingsBySlot[sl.slot_id];
        const chosenProv = savedProviderSelects['sel-' + sl.slot_id] || (b && b.provider_id) || '';
        const opts = cachedProviders.map(p => '<option value="' + esc(p.provider_id) + '"' + (p.provider_id === chosenProv ? ' selected' : '') + '>' + esc(p.name) + ' (' + p.base_credits_per_call + '点/次)</option>').join('');
        return '<div class="slot-box" data-slot-id="' + esc(sl.slot_id) + '" data-provider-session-id="' + esc(b?.provider_session_id) + '">'
          + '<div class="row" style="justify-content:space-between">'
          + '<div><strong>槽位 <code>' + esc(sl.slot_id) + '</code></strong> · Epoch ' + sl.epoch + ' / Rev ' + sl.rev + ' · 能力数 ' + sl.capabilities.length + '</div>'
          + '<span class="pill">' + (b ? ('已绑定: ' + esc(b.provider_id) + ' [' + esc(b.state) + ']') : '未绑定服务商') + '</span>'
          + '</div>'
          + (b?.metering_error ? '<p>计费待核对：' + esc(b.metering_error) + '，已确认至序号 ' + esc(String(b.last_metered_seq)) + '，请勿重复提交。</p>' : '')
          + '<pre>' + esc(JSON.stringify({ state_brief: sl.state_brief, active_methods: sl.active_methods }, null, 2)) + '</pre>'
          + '<div class="row">'
          + '<select id="sel-' + esc(sl.slot_id) + '" style="max-width:240px">' + opts + '</select>'
          + '<button data-action="bind">' + (b?.proactive_enabled ? '改为仅响应指令' : '绑定 · 仅响应指令') + '</button>'
          + (b?.proactive_enabled ? '<span class="pill">主动协助已开启 · 按量扣点</span>' : '<button class="secondary" data-action="proactive">绑定并开启主动协助（按量扣点）</button>')
          + (b ? '<button class="secondary" data-action="unbind">断开</button>' : '')
          + '</div>'
          + (b ? ('<div class="row" style="margin-top:10px">'
            + '<input id="cmd-' + esc(sl.slot_id) + '" data-slot-command placeholder="向伴玩智能体发送指令（如：将所有箱子推到目标位置 / 往上推箱子）" style="flex:1">'
            + '<button class="ok" data-action="invoke">请求伴玩服务</button>'
            + (pendingCommands.has(b.provider_session_id) ? '<button class="secondary" data-action="receipt">仅查上次回执</button>' : '')
            + '</div>') : '')
          + '</div>';
      }).join('');
      for (const [id, val] of Object.entries(savedCmdInputs)) {
        const restored = document.getElementById(id);
        if (restored && val) restored.value = val;
      }
      if (activeId && activeId.startsWith('cmd-')) {
        const focusEl = document.getElementById(activeId);
        if (focusEl) {
          focusEl.focus();
          if (activeSelStart !== null) {
            try { focusEl.setSelectionRange(activeSelStart, activeSelStart); } catch (_) {}
          }
        }
      }
    }

    // Ledger
    const ledger = billRes.ledger || [];
    if (ledger.length === 0) {
      document.getElementById('ledger-table').innerHTML = '<div style="font-size:13px;color:var(--muted)">暂无账单记录。</div>';
    } else {
      let lhtml = '<table><thead><tr><th>时间</th><th>类型</th><th>服务商 / 槽位</th><th>Tokens</th><th>变动点数</th><th>余额</th><th>摘要</th></tr></thead><tbody>';
      for (const item of ledger) {
        const dt = new Date(item.timestamp_ms).toLocaleTimeString();
        const deltaStr = item.delta_credits >= 0 ? ('+' + item.delta_credits) : String(item.delta_credits);
        lhtml += '<tr><td>' + esc(dt) + '</td><td><code>' + esc(item.kind) + '</code></td>'
          + '<td>' + esc(item.provider_id || '-') + (item.slot_id ? (' / <code>' + esc(item.slot_id) + '</code>') : '') + '</td>'
          + '<td>' + (item.total_tokens || 0) + '</td>'
          + '<td style="font-weight:700;color:' + (item.delta_credits >= 0 ? 'var(--ok)' : 'var(--danger)') + '">' + esc(deltaStr) + '</td>'
          + '<td>' + item.balance_after + '</td>'
          + '<td>' + esc(item.note) + '</td></tr>';
      }
      lhtml += '</tbody></table>';
      document.getElementById('ledger-table').innerHTML = lhtml;
    }
  } catch (e) {
    if (generation === refreshGeneration && authToken === tokenAtStart && e.status === 401) logout();
  }
}

(async function init() {
  if (authToken) {
    try {
      const me = await api('/api/v1/auth/me');
      enterApp(me.user, me.operator);
    } catch (e) {
      if (e.status === 401) logout();
      else showMsg('暂时无法确认登录状态，请刷新重试', true);
    }
  }
  setInterval(() => { if (authToken) refreshAll(); }, 3000);
})();
</script>
</body>
</html>
`
