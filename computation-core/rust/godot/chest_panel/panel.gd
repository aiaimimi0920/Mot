extends Node
## Installed only in the isolated sample. No dashboard/core/admin credential.
const Client = preload("res://chest_panel/control.gd")
var client := Client.new()
var key := OS.get_environment("MOT_CHEST_PANEL_TOKEN")
var endpoint := OS.get_environment("MOT_CHEST_PANEL_PORT_FILE")
var port := 0
var phase := "loading"
var method := "#01"
var binding := {}
var since := 0
var info: Label
var buttons := {}
var session := ""
var epoch := -1
var rev := -1
var warned := false

func _process(_dt: float) -> void:
	if key.is_empty() or endpoint.is_empty():
		set_process(false)
		return
	if not info:
		var scene := get_tree().current_scene
		if scene == null or not scene.get("is_delivery_ready"):
			return
		var layout := scene.get_node_or_null("Layout") as VBoxContainer
		if layout == null:
			return
		install(layout)
	if phase == "loading" and FileAccess.file_exists(endpoint):
		var value := FileAccess.get_file_as_string(endpoint).strip_edges()
		if value.is_valid_int() and int(value) in range(1,65536):
			port = int(value)
			show_state("idle","要我去右边的箱子看看吗？由你分别决定靠近和开箱。")
	if phase in ["offer","waiting"] and Time.get_ticks_msec() - since >= 30000:
		end_session("邀请过期，本次合作已停止。")
	elif phase in ["offer","waiting"] and not warned and Time.get_ticks_msec()-since>=25000:
		warned=true
		info.text+="（约五秒后自动结束，不用也没关系。）"

func install(layout: VBoxContainer) -> void:
	var row := HFlowContainer.new()
	layout.add_child(row)
	layout.move_child(row,layout.get_child_count()-2)
	info = Label.new()
	info.name = "PartnerNotice"
	info.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	layout.add_child(info)
	layout.move_child(info,row.get_index())
	for pair in [["Invite","邀请队友靠近"],["Agree","同意本步"],["Decline","这次不用"],["Result","查看批准结果并继续本步"],["Cancel","撤回合作"]]:
		var b := Button.new()
		b.name = "Partner"+pair[0]
		b.text = pair[1]
		row.add_child(b)
		buttons[pair[0]]=b
		b.pressed.connect(pressed.bind(pair[0]))
	# The original free-text chest request isn't an approval workflow.
	layout.get_node("Actions/ChestCommand").hide()
	show_state("loading","等待本机伴玩连接；请在独立玩家端决定是否授权。")

func show_state(next: String, text: String) -> void:
	phase=next
	info.text=text
	for k in buttons:
		var enabled: bool = (k=="Invite" and next=="idle") or (k in ["Agree","Decline"] and next=="offer") or (k=="Result" and next=="waiting") or (k=="Cancel" and next in ["idle","offer","waiting"])
		buttons[k].visible=enabled
		buttons[k].disabled=not enabled

func end_session(message: String) -> void:
	binding={}
	show_state("busy","正在结束本次合作……")
	var r := await client.request(get_tree(),port,key,"cancel",{})
	show_state("ended",message if r.get("ok")==true else "连接中断，无法确认撤回结果；请在 Hub 撤权。不会重试。")

func pressed(action: String) -> void:
	if not buttons.has(action) or buttons[action].disabled:
		return
	if action in ["Decline","Cancel"]:
		end_session("这次不做了。" if action=="Decline" else "已撤回合作，不再继续。")
		return
	var op: String = {"Invite":"chest_offer","Agree":"chest_confirm","Result":"chest_result"}[action]
	show_state("busy","正在核对本步，请稍候……")
	var r := await client.request(get_tree(),port,key,op,binding)
	if r.get("ok") != true:
		var why: String = {"expired":"邀请已过期。","stale_context":"局面已改变，旧邀请无效。","declined":"玩家未批准，不再继续。","revoked":"授权已撤回。","not_connected":"未连接或授权已结束。"}.get(r.get("error",""),"暂时无法确认结果，请检查本机连接或授权。")
		binding={}
		show_state("ended",why+" 不会重试。")
		return
	var result = r.get("result")
	if not result is Dictionary:
		show_state("ended","无法核对回复，已停止。")
		return
	if op=="chest_offer":
		if result.get("method")!=method or result.get("slot")!="slot-godot-demo" or result.get("actor")!="companion" or result.get("target")!="chest_R" or not result.get("ticket") is String or not result.get("session") is String:
			end_session("邀请不匹配，已停止。")
			return
		for k in ["epoch","rev"]:
			var n = result.get(k)
			if not (n is float or n is int) or n<0 or n>=9007199254740992 or n!=int(n):
				end_session("无法核对当前局面。")
				return
			result[k]=int(n)
		if method=="#02" and (session!=result.session or epoch!=result.epoch or rev!=result.rev):
			end_session("局面已改变，旧邀请无效。")
			return
		binding=result
		session=result.session
		epoch=result.epoch
		since=Time.get_ticks_msec()
		warned=false
		show_state("offer","只让队友走到右侧宝箱旁，不开箱？" if method=="#01" else "只让队友打开右侧宝箱？")
	elif result.get("awaiting_player")==true:
		show_state("waiting","请在独立 Hub 玩家端批准或拒绝，然后回来查看结果。")
	elif result.get("queue_id")==binding.get("ticket") and result.get("receipt",{}).get("state")=="succeeded" and result.receipt.get("actor")=="companion" and result.receipt.get("method_id")==method and result.get("epoch")==epoch and result.get("rev",-1)>binding.rev:
		binding={}
		rev=int(result.rev)
		if result.get("chat_delivered")!=true:
			show_state("ended","本步已完成，但聊天未确认送达；不再继续。")
		elif method=="#01":
			method="#02"
			buttons.Invite.text="邀请队友开箱"
			show_state("idle","队友已到箱旁。想开箱时再邀请，也可以到此为止。")
		else:
			show_state("ended","宝箱已打开，合作完成。")
	else:
		show_state("ended","未取得匹配的执行回执；不会重试。")
