extends RefCounted
## One bounded request; no reconnect, redirect, or write retry.
func request(tree: SceneTree, port: int, key: String, op: String, binding: Dictionary) -> Dictionary:
	var socket := StreamPeerTCP.new()
	if port <= 0 or port > 65535 or socket.connect_to_host("127.0.0.1", port) != OK:
		return {"error":"disconnected"}
	var deadline := Time.get_ticks_msec() + 18000
	var frame := {"op":op, "token":key}
	if not binding.is_empty():
		frame.binding = binding
	var bytes := (JSON.stringify(frame) + "\n").to_utf8_buffer()
	var sent := 0
	var reply := PackedByteArray()
	while Time.get_ticks_msec() < deadline:
		socket.poll()
		if socket.get_status() == StreamPeerTCP.STATUS_CONNECTED:
			if sent < bytes.size():
				var wrote := socket.put_partial_data(bytes.slice(sent))
				if wrote[0] != OK:
					break
				sent += int(wrote[1])
			var n := socket.get_available_bytes()
			if n > 8192 - reply.size():
				break
			if n > 0:
				var read := socket.get_partial_data(n)
				if read[0] != OK:
					break
				reply.append_array(read[1])
				if reply.has(10):
					var data = JSON.parse_string(reply.get_string_from_utf8())
					if data is Dictionary:
						return data
					break
		elif socket.get_status() != StreamPeerTCP.STATUS_CONNECTING:
			break
		await tree.process_frame
	return {"error":"disconnected"}
