extends RefCounted
## Keep input permission, capture and recognition readiness distinct.

const HOLD_PROMPT := "🎙 正在收音（松开 V 键或按钮结束）…"
const _READY := Color("#A7F3D0")
const _WAIT := Color("#FBBF24")
const OFFLINE_RECOVERY := "语音未连接或未授权 · 可先输入文字指令"
const _OFFLINE := [OFFLINE_RECOVERY, _WAIT]
const _OFF := ["麦克风已关闭 · 点击「麦克风关」选择收音模式", _READY]
const _SPEAKING := [
	["🔊 伴玩说话中 · 按住 V 或麦克风按钮可打断", Color("#FDE68A")],
	["🔊 伴玩说话中 · 随时开口或按住 V 可打断", Color("#FDE68A")],
]
const _LOCAL_PENDING := ["本地识别未就绪 · 首句转写可能延迟", _WAIT]
const _UNKNOWN := ["语音识别状态未知", _WAIT]
const _SHERPA := [
	["● Sherpa 流式离线 · 仅按住 V 说话", _READY],
	["● Sherpa 流式离线 · 双模全开 (自由麦+按V)", _READY],
]
const _CLOUD := [
	["● 云端 STT · 仅按住 V 说话", _READY],
	["● 云端 STT · 双模全开 (自由麦+按V)", _READY],
]
const _SAPI := [
	["● 本地 SAPI · 仅按住 V 说话", _READY],
	["● 本地 SAPI · 双模全开 (自由麦+按V)", _READY],
]

static func retired(ctrl: MotVoiceCompanionController, source: String) -> bool:
	if source.is_empty():
		return false
	return not ctrl.online or ctrl.interaction_mode == "off" or not ctrl.capturing \
		or ctrl.capture_mode != source or (source == "hands_free_vad" and not ctrl.hands_free_enabled)

static func describe(ctrl: MotVoiceCompanionController) -> Array:
	if not ctrl.online:
		return _OFFLINE
	if ctrl.interaction_mode == "off":
		return _OFF
	if ctrl.tts_speaking:
		return _SPEAKING[int(ctrl.interaction_mode == "dual_active" and ctrl.hands_free_enabled)]
	var route := ctrl.active_asr_route
	var mode := int(ctrl.hands_free_enabled)
	if route == "local-sherpa/not-ready":
		return _LOCAL_PENDING
	if route.begins_with("local-sherpa/"):
		return _SHERPA[mode]
	if route.begins_with("cloud-openai/"):
		return _CLOUD[mode]
	if route.begins_with("local-windows-sapi/"):
		return _SAPI[mode]
	return _UNKNOWN
