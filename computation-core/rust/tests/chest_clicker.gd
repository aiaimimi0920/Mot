extends Node
## Headless synthetic player. No daemon socket, game state setters or Hub credentials.
var index := 0
var previous := ""
var notices := 0
func _process(_dt: float) -> void:
	var scene := get_tree().current_scene
	if not scene:
		return
	var label := scene.find_child("PartnerNotice",true,false) as Label
	if not label or not label.is_visible_in_tree():
		return
	if previous!=label.text:
		print("PANEL_NOTICE ",label.text)
		previous=label.text
		var f := FileAccess.open("res://notice-%d.txt" % notices,FileAccess.WRITE)
		f.store_string(previous)
		f.close()
		notices+=1
	var path := "res://click-%d" % index
	if not FileAccess.file_exists(path):
		return
	var key := FileAccess.get_file_as_string(path)
	var twice := key=="DoubleAgree"
	var b := scene.find_child("Partner"+("Agree" if twice else key),true,false) as Button
	if not b or not b.is_visible_in_tree() or b.disabled:
		return
	index+=1
	print("PANEL_PRESS ",key)
	b.pressed.emit()
	if twice:
		b.pressed.emit()
