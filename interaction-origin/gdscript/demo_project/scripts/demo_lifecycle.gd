extends RefCounted
## One live demo per runtime/slot, with durable monotonic epochs across restarts.

const StrictJson = preload("res://addons/g2a_origin/g2a_strict_json.gd")
const MAX_SAFE_EPOCH := 9007199254740991

var _instance_lock := TCPServer.new()

static func instance_lock_port(runtime_file: String, slot_id: String) -> int:
	var canonical := ProjectSettings.globalize_path(runtime_file).simplify_path()
	if OS.get_name() == "Windows":
		canonical = canonical.to_lower()
	var key := canonical + "|" + slot_id
	return 45000 + key.sha256_text().substr(0, 8).hex_to_int() % 12000

static func next_epoch(previous: Variant, now_ms: int) -> int:
	if typeof(previous) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(float(previous)):
		return 0
	if float(previous) < 0 or float(previous) != floor(float(previous)) or float(previous) >= MAX_SAFE_EPOCH:
		return 0
	var epoch := maxi(int(previous) + 1, now_ms)
	return epoch if epoch >= 1 and epoch <= MAX_SAFE_EPOCH else 0

func acquire(runtime_file: String, slot_id: String) -> Dictionary:
	if not acquire_instance(runtime_file, slot_id):
		return {"ok": false, "error": "同一 Hub 的示例已运行，或单实例保护端口被占用；本次未发布。"}
	return _persist_epoch(runtime_file, slot_id)

func acquire_instance(runtime_file: String, slot_id: String) -> bool:
	var port := instance_lock_port(runtime_file, slot_id)
	return _instance_lock.listen(port, "127.0.0.1") == OK

func _persist_epoch(runtime_file: String, slot_id: String) -> Dictionary:
	var path := runtime_file + "." + slot_id + ".state.json"
	var previous: Variant = 0
	if FileAccess.file_exists(path):
		var parsed := StrictJson.parse(FileAccess.get_file_as_string(path))
		if not parsed["ok"] or typeof(parsed["data"]) != TYPE_DICTIONARY:
			return _failure("示例 epoch 状态损坏；为保护已有 Hub 状态，本次启动已停止。")
		var state: Dictionary = parsed["data"]
		if state.get("g2a_version") != "0.0.1" or state.get("slot_id") != slot_id:
			return _failure("示例 epoch 状态不匹配；未覆盖已有文件。")
		previous = state.get("epoch")
	var epoch := next_epoch(previous, int(Time.get_unix_time_from_system() * 1000.0))
	if epoch == 0:
		return _failure("示例 epoch 非法或已耗尽，未向 Hub 发布。")
	var state_file := FileAccess.open(path, FileAccess.WRITE)
	if state_file == null:
		return _failure("无法持久化示例 epoch，未向 Hub 发布。")
	state_file.store_string(JSON.stringify({"g2a_version": "0.0.1", "slot_id": slot_id, "epoch": epoch}))
	state_file.flush()
	var write_error := state_file.get_error()
	state_file.close()
	if write_error != OK:
		return _failure("写入示例 epoch 失败，未向 Hub 发布。")
	return {"ok": true, "epoch": epoch}

func release() -> void:
	_instance_lock.stop()

func _failure(message: String) -> Dictionary:
	release()
	return {"ok": false, "error": message}
