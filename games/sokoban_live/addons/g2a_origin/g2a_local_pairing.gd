extends RefCounted
## Local discovery only. Never return or log the Core credential to an Origin.

const WIRE_VERSION := "0.0.1"
const StrictJson = preload("g2a_strict_json.gd")

static func runtime_path() -> String:
	var path := OS.get_environment("G2A_HUB_RUNTIME_FILE")
	if path != "":
		return path
	if OS.get_name() == "Windows":
		var local_app := OS.get_environment("LOCALAPPDATA")
		if local_app != "":
			return local_app.path_join("G2A/hub.runtime.json")
	return OS.get_environment("HOME").path_join(".g2a/hub.runtime.json")

static func discover(require_pairing: bool = false, path: String = "") -> Dictionary:
	if path == "":
		path = runtime_path()
	if not FileAccess.file_exists(path):
		if FileAccess.file_exists(path + ".pairing.json"):
			return _failure("runtime_missing_with_pairing")
		return {"ok": false, "missing": true, "error": "runtime_missing"}
	var manifest := _read_object(path)
	if manifest.is_empty():
		return _failure("runtime_invalid")
	var sidecar_path := path + ".pairing.json"
	if not FileAccess.file_exists(sidecar_path):
		if require_pairing:
			return _failure("pairing_missing")
		if not is_loopback_origin(manifest.get("origin_url")):
			return _failure("origin_url_not_loopback")
		return {"ok": true, "paired": false, "origin_url": manifest["origin_url"]}
	return validate_pair(manifest, _read_object(sidecar_path))

static func validate_pair(manifest: Dictionary, pairing: Dictionary) -> Dictionary:
	if manifest.get("g2a_version") != WIRE_VERSION or pairing.get("g2a_version") != WIRE_VERSION:
		return _failure("pairing_version_invalid")
	var pid: Variant = manifest.get("pid")
	if typeof(pid) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(float(pid)) or float(pid) < 1 or float(pid) != floor(float(pid)):
		return _failure("runtime_pid_invalid")
	if typeof(pairing.get("pid")) not in [TYPE_INT, TYPE_FLOAT] or pairing["pid"] != pid:
		return _failure("pairing_pid_mismatch")
	if not is_loopback_origin(manifest.get("origin_url")) or pairing.get("origin_url") != manifest["origin_url"]:
		return _failure("pairing_origin_mismatch")
	var token: Variant = pairing.get("origin_token")
	if typeof(token) != TYPE_STRING or token.is_empty():
		return _failure("origin_token_missing")
	for index in range(token.length()):
		var code: int = token.unicode_at(index)
		if code < 0x21 or code > 0x7E:
			return _failure("origin_token_invalid")
	return {"ok": true, "paired": true, "origin_url": manifest["origin_url"], "origin_token": token}

static func is_loopback_origin(value: Variant) -> bool:
	if typeof(value) != TYPE_STRING:
		return false
	var pattern := RegEx.new()
	pattern.compile("^http://(127\\.0\\.0\\.1|\\[::1\\]):([0-9]{1,5})/?$")
	var matched := pattern.search(value)
	if matched == null:
		return false
	var port := matched.get_string(2).to_int()
	return port > 0 and port <= 65535

static func _read_object(path: String) -> Dictionary:
	var bytes := FileAccess.get_file_as_bytes(path)
	var text := bytes.get_string_from_utf8()
	if text.to_utf8_buffer() != bytes:
		return {}
	var parsed := StrictJson.parse(text)
	if parsed["ok"] and typeof(parsed["data"]) == TYPE_DICTIONARY:
		return parsed["data"]
	return {}

static func _failure(reason: String) -> Dictionary:
	return {"ok": false, "missing": false, "error": reason}
