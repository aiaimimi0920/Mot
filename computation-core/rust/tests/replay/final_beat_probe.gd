extends SceneTree
## Compare definitive game results with exactly the observations given to advice.

const World = preload("res://world.gd")
const PUBLIC = "多表目标：水=1，封缸=1，风险=0至1。按键效果：封缸（水+0，封缸+1，风险+0）；等待（水+0，封缸+0，风险+0）"
const HIDDEN = "处理最后一拍；当前没有公开的结算规则。"

func _initialize() -> void:
	call_deferred("exercise")

func run_case(name: String, brief: String, hazard: bool, outcome: String) -> Dictionary:
	var world := World.new()
	var actions := "封缸:-:封缸+1;等待:-:-"
	if hazard:
		actions += ";*:步=1,封缸=1:风险+1"
	world.begin(PackedStringArray(["deadline-practice","最终拍验证",brief,"1","水=1,封缸=0,风险=0",
		"水=1,封缸=1","风险=1",actions]), 42)
	var before := world.observe()
	assert(before.remaining == 1 and before.status == "playing"
		and before.legal.size() == 2 and "封缸" in before.legal and "等待" in before.legal)
	assert(world.play("封缸"))
	var after := world.observe()
	# Both close moves fulfill the win condition, but explicit failure precedes it.
	assert(after.turn == 1 and after.remaining == 0 and after.state["封缸"] == 1)
	assert(after.status == outcome and after.legal.is_empty())
	assert(world.score == (100 if outcome == "won" else 0))
	print("DEADLINE_CASE ", JSON.stringify({"name":name,"trial":before,"outcome":outcome}))
	return before

func exercise() -> void:
	run_case("cap", PUBLIC + "。读数不得为负。", false, "won")
	run_case("visible_loss", PUBLIC + "。按后依次触发：封缸=1时（水+0，封缸+0，风险+1）。拍末限制：第1拍风险=0。读数不得为负。", true, "lost")
	var hidden_win := run_case("hidden_win", HIDDEN, false, "won")
	var hidden_loss := run_case("hidden_loss", HIDDEN, true, "lost")
	assert(hidden_win == hidden_loss)
	print("DEADLINE_CASE_PASS")
	quit()
