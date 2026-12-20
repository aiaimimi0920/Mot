// A status read is diagnostic only. Never transfer an unsaved mic grant to another game.
let voiceControllerEpoch = null;
let voiceRefresh = 0;

function bindVoiceController(epoch) {
  const next = Number.isSafeInteger(epoch) && epoch > 0 ? epoch : null;
  const select = document.getElementById('voice-interaction-mode');
  for (const option of select.options) {
    if (option.value && option.value !== 'off') option.disabled = !next;
  }
  if (next !== voiceControllerEpoch && select.value !== 'off') select.value = '';
  voiceControllerEpoch = next;
}

function localAsrNotice(status) {
  if (status.active_asr_route !== 'local-sherpa/not-ready' || status.sherpa_ready) return '';
  if (status.sherpa_warmup === null) return '（正在预热）';
  if (status.sherpa_warmup?.failure === 'listen_timeout') return '（本地识别启动超时，使用时将重试）';
  if (status.sherpa_warmup?.failure) return '（本地识别预热失败，使用时将重试）';
  return '';
}

async function refreshVoiceStatus(forceHydrateForm) {
  if (!authToken || !operator) return;
  const token = authToken;
  const refresh = ++voiceRefresh;
  const banner = document.getElementById('voice-status-banner');
  if (!banner) return;
  try {
    const headers = authToken ? { 'Authorization': 'Bearer ' + authToken } : {};
    const resp = await fetch('/api/v1/voice/status', { headers });
    const data = await resp.json().catch(() => ({ ok: false }));
    if (token !== authToken || !operator || refresh !== voiceRefresh) return;
    if (!resp.ok || !data || data.ok !== true) {
      bindVoiceController(null);
      banner.innerHTML = '⚠️ 本地语音引擎未就绪：' + esc((data && data.error) || '离线');
      return;
    }
    bindVoiceController(data.controller_epoch);
    const modeLabel = data.interaction_mode === 'dual_active'
      ? '双模全开（自由麦 VAD + 按住 V 说话 + 开口打断）'
      : (data.interaction_mode === 'push_to_talk_only' ? '仅按住说话 (V)' : '已关闭收音');
    banner.innerHTML = '🟢 <strong>语音引擎在线</strong> ｜ ' + (voiceControllerEpoch ? '游戏已连接' : '等待游戏连接，不能开麦')
      + ' ｜ 收音: <code>' + esc(modeLabel)
      + '</code> ｜ ASR: <code>' + esc(data.active_asr_route || '-')
      + '</code>' + localAsrNotice(data) + ' ｜ TTS: <code>' + esc(data.active_tts_route || '-')
      + '</code> ｜ 累计识别 ' + Number(data.total_utterances || 0) + ' 句 · 打断 ' + Number(data.total_barge_ins || 0) + ' 次';
    if ((!voiceConfigHydrated || forceHydrateForm) && data.config) {
      voiceConfigHydrated = true;
      document.getElementById('voice-interaction-mode').value = '';
      document.getElementById('voice-tts-enabled').value = String(data.tts_enabled !== false);
      if (data.config.asr) {
        document.getElementById('voice-asr-provider').value = data.config.asr.provider || 'auto';
        document.getElementById('voice-stt-url').value = data.config.asr.cloud_base_url || '';
        document.getElementById('voice-stt-model').value = data.config.asr.cloud_model || 'whisper-1';
      }
      if (data.config.tts) {
        document.getElementById('voice-tts-provider').value = data.config.tts.provider || 'auto';
        document.getElementById('voice-tts-url').value = data.config.tts.cloud_base_url || '';
        document.getElementById('voice-tts-model').value = data.config.tts.cloud_model || 'gpt-4o-mini-tts';
      }
    }
  } catch (e) {
    if (token !== authToken || !operator || refresh !== voiceRefresh) return;
    bindVoiceController(null);
    banner.textContent = '⚠️ 语音引擎状态获取异常: ' + e.message;
  }
}

function clearVoiceSecrets() {
  for (const prefix of ['voice-stt', 'voice-tts']) {
    document.getElementById(prefix + '-key').value = '';
    document.getElementById(prefix + '-clear').checked = false;
  }
}

function voiceKeyUpdate(prefix) {
  const key = document.getElementById(prefix + '-key').value.trim();
  const clear = document.getElementById(prefix + '-clear').checked;
  if (key && clear) throw new Error('输入新密钥与清除密钥不能同时选择');
  return clear ? '' : (key || '__KEEP__');
}

async function disableVoiceInput() {
  document.getElementById('voice-interaction-mode').value = '';
  try {
    const data = await api('/api/v1/voice/mode', {method:'POST', body:JSON.stringify({mode:'off'})});
    if (data.interaction_mode !== 'off') throw new Error('未确认关闭');
    showMsg('已关闭收音', false);
    await refreshVoiceStatus(false);
  } catch (e) {
    showMsg('无法确认关麦：' + e.message, true);
  }
}

async function saveVoiceConfig() {
  try {
    if (!operator || !voiceConfigHydrated) throw new Error('请先刷新并确认语音引擎状态');
    const mode = document.getElementById('voice-interaction-mode').value;
    document.getElementById('voice-interaction-mode').value = '';
    const enabling = mode === 'dual_active' || mode === 'push_to_talk_only';
    if (enabling && !voiceControllerEpoch) throw new Error('请连接游戏后再选择收音模式');
    const ttsEnabled = document.getElementById('voice-tts-enabled').value === 'true';
    const sttKey = voiceKeyUpdate('voice-stt');
    const ttsKey = voiceKeyUpdate('voice-tts');
    const saved = await api('/api/v1/voice/config', {
      method: 'POST',
      body: JSON.stringify({
        controller_epoch: enabling ? voiceControllerEpoch : undefined,
        asr: {
          provider: document.getElementById('voice-asr-provider').value,
          cloud_base_url: document.getElementById('voice-stt-url').value.trim(),
          cloud_model: document.getElementById('voice-stt-model').value.trim(),
          cloud_api_key: sttKey
        },
        tts: {
          provider: document.getElementById('voice-tts-provider').value,
          enabled: ttsEnabled,
          cloud_base_url: document.getElementById('voice-tts-url').value.trim(),
          cloud_model: document.getElementById('voice-tts-model').value.trim(),
          cloud_api_key: ttsKey
        },
        vad: mode ? {
          voice_input_enabled: mode !== 'off',
          hands_free_enabled: mode === 'dual_active'
        } : undefined
      })
    });
    clearVoiceSecrets();
    showMsg(saved.input_revoked === 'asr_destination_changed'
      ? '识别服务已切换，原收音授权已取消。请重新选择收音模式后保存'
      : '语音设置已更新；游戏断开后将自动关麦', false);
    await refreshVoiceStatus(true);
  } catch (e) {
    if (e.status === 409) {
      bindVoiceController(null);
      showMsg('游戏连接已改变，未保存。请刷新后重新选择收音模式', true);
      return;
    }
    showMsg('保存语音配置失败：' + e.message, true);
  }
}
