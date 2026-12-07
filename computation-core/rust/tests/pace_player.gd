extends Node
## Fixed synthetic clicks on actual controls. Never reads the control token.
var index:=0
var updates:=0
var previous:=""
var asked_at:=-1
func attach(host:Node)->void:
	host.add_child(self)
	host.connection.sdk.ai_chat_delivered.connect(func(audience,text):
		if audience=="player_only" and host.companion_line.is_visible_in_tree() and host.companion_line.text==text:
			if text=="这局先歇一下也好。":
				print("PACE_LOSS_LABEL ",text))

func _process(_dt:float)->void:
	var scene:=get_tree().current_scene
	if not scene:return
	var s:=scene.find_child("PaceStatus",true,false) as Label
	var a:=scene.find_child("PaceReply",true,false) as Label
	if not s or not a or not s.is_visible_in_tree() or not a.is_visible_in_tree():return
	var state:=JSON.stringify({"mode":s.text,"reply":a.text})
	if asked_at>=0 and a.text!="" and a.text!="我看看这一步……":
		print("PACE_ASK_MS ",Time.get_ticks_msec()-asked_at)
		asked_at=-1
	if previous!=state:
		previous=state
		var f:=FileAccess.open("res://pace-%s-%d.json"%[OS.get_environment("MOT_TEST_ROUND"),updates],FileAccess.WRITE)
		f.store_string(state)
		f.close()
		updates+=1
	var path:="res://pace-click-%s-%d"%[OS.get_environment("MOT_TEST_ROUND"),index]
	if FileAccess.file_exists(path):
		var command:=FileAccess.get_file_as_string(path)
		var b:=scene.find_child("Pace"+("Ask" if command=="AskReorder" else command),true,false) as Button
		if b and b.is_visible_in_tree() and not b.disabled:
			index+=1
			b.pressed.emit()
			if command in ["Ask","AskReorder"] and b.disabled and a.text=="我看看这一步……":
				asked_at=Time.get_ticks_msec()
				b.pressed.emit() # disabled handler must not start another request
				print("PACE_BUSY")
				if command=="AskReorder":
					var tray:Node=b.get_parent().get_parent().bridge.hall.tray
					var first:=tray.get_child(0)
					tray.move_child(first,-1)
					tray.move_child(first,0) # preserve synthetic player's subsequent choice
