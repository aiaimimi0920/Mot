extends VBoxContainer
## Player-only Field Trials controls. The transport is also used by the chest panel;
## this panel gets its own token and cannot confirm, move, or read memory records.
const Client = preload("res://online/panel_control.gd")
var bridge: Node
var client := Client.new()
var key := OS.get_environment("MOT_FIELD_PANEL_TOKEN")
var endpoint := OS.get_environment("MOT_FIELD_PANEL_PORT_FILE")
var port := 0
var mode := ""
var busy := false
var following := false
var board := ""
var status := Label.new()
var reply := Label.new()
var row := HFlowContainer.new()
var buttons := {}
var next_check := 0
var generation := 0
var failures := 0

func attach(host: Node) -> void:
	if key.is_empty() or endpoint.is_empty():
		free()
		return
	bridge=host
	host.hall.tray.child_order_changed.connect(invalidate)
	host.hall.add_child(self)
	status.name="PaceStatus"
	reply.name="PaceReply"
	reply.autowrap_mode=TextServer.AUTOWRAP_WORD_SMART
	add_child(status)
	add_child(row)
	add_child(reply)
	for pair in [["Ask","问队友：下一步呢？"],["Less","少提示 · 本局只在胜负时说"],["Save","下次也这样"],["No","不用记住"],["QuietOnce","仅这次安静"],["Saved","查看下次的提示设置"],["Quiet","只在我问时回答，并清除已保存设置"],["Reconnect","检查本机连接"]]:
		var b:=Button.new()
		b.name="Pace"+pair[0]
		b.text=pair[1]
		row.add_child(b)
		buttons[pair[0]]=b
		b.pressed.connect(press.bind(pair[0]))
	draw_mode()

func invalidate()->void:
	generation+=1
	reply.text=""

func draw_mode() -> void:
	status.text={"":"等待本机伴玩授权。","key_only":"少提示：只在亲历的胜负时说一次。","on_request":"安静：只在你问时回答。","timely":"适时陪伴已开启。"}.get(mode,"等待授权。")
	for k in buttons:
		if k=="Reconnect":
			buttons[k].visible=failures>0
			buttons[k].disabled=busy or failures==0
			continue
		buttons[k].visible=k not in ["Save","No"] or following
		buttons[k].disabled=busy or mode.is_empty() or not buttons[k].visible

func _process(_dt: float) -> void:
	var current:String=bridge.hall.info.text
	if board!=current:
		reply.text=""
		board=current
	if (port==0 or (failures>0 and not busy and Time.get_ticks_msec()>=next_check)) and FileAccess.file_exists(endpoint):
		var n:=FileAccess.get_file_as_string(endpoint).strip_edges()
		if n.is_valid_int() and int(n)>0 and int(n)<=65535:
			port=int(n)
	if port!=0 and not busy and Time.get_ticks_msec()>=next_check:
		request("presence_status")

func press(k:String) -> void:
	if buttons[k].disabled:
		return
	if k=="Reconnect":
		next_check=0
		return
	if k=="No":
		following=false
		reply.text="不会保存这次选择。"
		draw_mode()
		return
	request({"Ask":"ask_next","Less":"field_key_once","Save":"field_key_save","Quiet":"field_quiet_clear","QuietOnce":"field_quiet_once","Saved":"presence_saved"}[k])

func request(op:String) -> void:
	busy=true
	draw_mode()
	var start_board:String=bridge.hall.info.text
	var start_generation:=generation
	if op=="ask_next":
		reply.text="我看看这一步……"
	var response:=await client.request(get_tree(),port,key,op,{})
	busy=false
	next_check=Time.get_ticks_msec()+4000
	var result=response.get("result")
	if response.get("ok")!=true or not result is Dictionary:
		failures=mini(4,failures+1)
		next_check=Time.get_ticks_msec()+mini(30000,4000*(1<<(failures-1)))
		mode=""
		following=false
		reply.text=""
		draw_mode()
		status.text="未连接或授权已结束。"
		return
	failures=0
	if op=="ask_next":
		if generation!=start_generation or bridge.hall.info.text!=start_board:
			reply.text="局面变了，刚才的建议不再显示。需要时可以再问。"
		else:
			if not result.get("choice"):
				var why = result.get("why")
				reply.text=why if why is String and not why.is_empty() else "当前没有可提供的下一步建议。"
			elif str(result.why).contains(str(result.choice)):
				reply.text=str(result.why)
			else:
				reply.text="可以考虑「%s」。%s" % [result.choice,result.why]
			var note = result.get("observed_change")
			if note is String and not note.is_empty():
				reply.text+="\n"+note
	elif op=="presence_saved":
		reply.text={"timely":"下次：适时陪伴。","key_only":"下次：仅胜负时提醒。"}.get(result.get("saved_mode"),"没有保存的提示偏好，下次只回答提问。")
	else:
		mode=result.get("mode","")
		if op!="presence_status":
			following=op=="field_key_once"
			reply.text={"field_key_once":"仅本局生效。要为下次记住吗？","field_quiet_once":"这次不主动说话，下次的设置不变。","field_key_save":"只记住提示频率，不保存对话。","field_quiet_clear":"已停止主动提示。下次默认也只回答提问。"}[op]
	draw_mode()
