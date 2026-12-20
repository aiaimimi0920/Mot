const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'platform_voice.js'), 'utf8');

function fixture() {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, { value: '', checked: false });
    return elements.get(id);
  };
  const select = element('voice-interaction-mode');
  select.options = ['', 'off', 'dual_active', 'push_to_talk_only'].map(value => ({ value }));
  const calls = [];
  const messages = [];
  const context = vm.createContext({
    authToken: 'test', operator: true, voiceConfigHydrated: false, esc: String,
    document: { getElementById: element },
    showMsg: (text, error) => messages.push({ text, error }),
    api: async (target, options) => {
      calls.push([target, JSON.parse(options.body)]);
      return { ok: true, interaction_mode: 'off' };
    },
  });
  vm.runInContext(source, context);
  const response = epoch => ({
    ok: true, json: async () => ({ ok: true, controller_epoch: epoch, config: {} }),
  });
  const refresh = epoch => {
    context.fetch = async () => response(epoch);
    return context.refreshVoiceStatus(false);
  };
  return { context, select, calls, messages, refresh, response };
}

test('only show a safe boot hint for a currently unavailable local route', () => {
  const { context } = fixture();
  const notice = context.localAsrNotice;
  const status = { active_asr_route: 'local-sherpa/not-ready', sherpa_ready: false };
  assert.equal(notice(status), '');
  status.sherpa_warmup = null;
  assert.match(notice(status), /正在预热/);
  status.sherpa_warmup = { failure: 'listen_timeout' };
  assert.match(notice(status), /启动超时/);
  status.sherpa_warmup = { failure: '<private>' };
  assert.match(notice(status), /预热失败/);
  assert.doesNotMatch(notice(status), /private/);
  assert.equal(notice({ ...status, sherpa_ready: true }), '');
  assert.equal(notice({ ...status, active_asr_route: 'cloud-openai/model' }), '');
});

test('no game: opening disabled, settings and emergency off still work', async () => {
  const { context, select, calls, refresh } = fixture();
  await refresh(null);
  assert.ok(select.options.slice(2).every(option => option.disabled));
  select.value = 'dual_active';
  await context.saveVoiceConfig();
  assert.equal(calls.length, 0);
  await context.saveVoiceConfig();
  assert.equal('vad' in calls[0][1], false);
  assert.equal('controller_epoch' in calls[0][1], false);
  await context.disableVoiceInput();
  assert.deepEqual(calls[1], ['/api/v1/voice/mode', { mode: 'off' }]);
});

test('selection never follows a replacement game or an out-of-order status response', async () => {
  const { context, select, calls, refresh, response } = fixture();
  await refresh(1);
  select.value = 'dual_active';
  let release;
  context.fetch = () => new Promise(resolve => { release = resolve; });
  const delayed = context.refreshVoiceStatus(false);
  await refresh(2);
  assert.equal(select.value, '');
  select.value = 'push_to_talk_only';
  release(response(1));
  await delayed;
  await context.saveVoiceConfig();
  assert.equal(calls[0][1].controller_epoch, 2);
  assert.deepEqual(calls[0][1].vad, { voice_input_enabled: true, hands_free_enabled: false });
});

test('a stale form is refused without retry or implicit re-enable', async () => {
  const { context, select, messages, refresh } = fixture();
  await refresh(3);
  let attempts = 0;
  context.api = async () => { attempts++; throw Object.assign(new Error('stale'), { status: 409 }); };
  select.value = 'dual_active';
  await context.saveVoiceConfig();
  assert.equal(attempts, 1);
  assert.ok(messages.at(-1).error);
  assert.equal(select.value, '');
  assert.ok(select.options.slice(2).every(option => option.disabled));
});

test('a destination-only save explains revocation and never grants input implicitly', async () => {
  const { context, select, messages, refresh } = fixture();
  await refresh(3);
  let calls = 0;
  context.api = async (path, options) => {
    calls++;
    assert.equal(path, '/api/v1/voice/config');
    assert.equal('vad' in JSON.parse(options.body), false);
    return { ok: true, interaction_mode: 'off', input_revoked: 'asr_destination_changed' };
  };
  await context.saveVoiceConfig();
  assert.equal(calls, 1);
  assert.equal(select.value, '');
  assert.match(messages.at(-1).text, /原收音授权已取消/);
});
