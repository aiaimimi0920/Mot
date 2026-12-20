# Dot-sourced by Test-PaceUI; the player follows a fixed sequence, not a ticket.
$estimate=$originEnv.MOT_TEST_ESTIMATE -eq '1'
if (!$PaceUI -or !$HealthyPair -or !$ExplicitLoopback -or (!$estimate -and $originEnv.MOT_TEST_REPLAN -ne '1')) {
    throw 'Use live.ps1 -ExplicitLoopback -HealthyPair -PaceUI with MOT_TEST_PACE_PROFILE=goal-replan or effect-estimate'
}
$profileName=if ($estimate) {'estimate'} else {'replan'}
$steps=if ($estimate) {8} else {6}
$i=0
$script:notice=0
$script:click=0
Start-TestAgent
if (!(Open-TestSession)) {throw 'expected a fresh explicit fixture grant'}
$v=View-TestFrame
if ($v.turn -ne 0 -or $v.observed_change -or $v.chat_delivered) {throw 'unexpected initial evidence'}
[IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
$null=Read-Pace mode $t.quiet
$observations=@()
$previousTicket=$null
foreach ($turn in 0..($steps-1)) {
    if ($v.turn -ne $turn -or $v.status -ne 'Playing' -or $v.chat_delivered) {throw "unexpected frame: $turn"}
    if ($estimate) {
        $note=[string]$v.observed_change
        if ($turn -lt 7) {
            if ($v.suggestion -or !$v.advice_explanation.Contains('配料')) {throw "unverified dose became actionable: $turn"}
            $expected=$v.advice_explanation
        } else {
            if ($v.suggestion.choice -cne '封缸' -or $v.suggestion.reason -cne 'public_finish' -or !$v.suggestion.ticket) {
                throw 'measured order not recognized'
            }
            $expected=$v.suggestion.explanation
        }
        if ($note.Contains('预计') -ne ($turn -eq 4)) {throw "incorrect prediction window: $turn"}
        if ($turn -eq 4 -and (!$note.Contains('以「底液」开头，下一拍预计为水 3、色素 5') -or
            !$note.Contains('4 拍调整，另留 1 拍「封缸」'))) {throw 'incorrect multi-dose projection'}
        if ($turn -eq 5 -and !$note.Contains('推算应为水 3、色素 5，实际为水 3、色素 6。已停止')) {
            throw 'unexpected settlement did not retract estimate'
        }
    } else {
        $choice=@('运二','运二','运一','运一','运二','运二')[$turn]
        $explain=@('','目标差距没变','暂时避开','更接近目标','离目标更远','更接近目标')[$turn]
        if ($v.suggestion.choice -cne $choice -or !$v.suggestion.ticket -or $v.suggestion.ticket -eq $previousTicket) {
            throw "wrong or stale first edge: $turn"
        }
        if (($v.suggestion.reason -ceq 'public_goal_detour') -ne ($turn -eq 2)) {throw "unexpected detour: $turn"}
        if ($turn -eq 2 -and !$v.suggestion.explanation.Contains('4 拍的走法')) {throw 'wrong detour cost'}
        if ($turn -and !$v.observed_change.Contains($explain)) {throw "wrong goal progress: $turn"}
        $expected=$v.suggestion.explanation
    }
    if ($turn) {
        if (!$v.observed_change) {throw "missing player evidence: $turn"}
        $expected+="`n"+$v.observed_change
    }
    Press-Pace Ask
    $ui=Read-Pace reply $expected
    if ($ui.reply -cne $expected) {throw "ask and observation disagree: $turn"}
    $observations+=[ordered]@{turn=$turn;rev=$v.rev;choice=$v.suggestion.choice;reason=$v.suggestion.reason;label=$ui.reply}
    $previousTicket=$v.suggestion.ticket
    $priorRev=$v.rev
    $v=Next-PlayerFrame $v
    if ($v.rev -le $priorRev) {throw 'non-advancing frame'}
}
if ($v.status -ne 'Won' -or $v.suggestion -or $v.chat_delivered -or
    (Pending queue_prompts) -or (Test-Path "$work/$profileName.sqlite*")) {throw 'unexpected terminal state or side effect'}
$agentExit=Stop-EpochCandidate
[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
if (!$origin.WaitForExit(10000) -or $origin.ExitCode) {throw 'game exit failed'}
$lines=[IO.File]::ReadAllLines("$work/game.log")
$buttons=@($lines -cmatch '^GOAL_UI ' | ForEach-Object {$_.Substring(8) | ConvertFrom-Json})
if (($buttons.turn -join ',') -ne (1..$steps -join ',') -or @($lines -match '^HINT_PLAYER_STEP ').Count -ne $steps -or
    @($lines -match '^TRIAL_(CHAT|EFFECT|TRANSPORT_FAILURE)|SCRIPT ERROR').Count) {
    throw 'wrong player buttons, visible gauges or delivery side effects'
}
if ($estimate) {
    if (($buttons.button -join ',') -cne '底液,底液,浓浆,浓浆,底液,底液,底液,封缸' -or
        ($buttons.state.水 -join ',') -ne '1,2,2,2,3,4,5,5' -or ($buttons.state.色素 -join ',') -ne '1,2,3,4,6,7,8,8' -or
        ($buttons.state.封缸 -join ',') -ne '0,0,0,0,0,0,0,1') {throw 'unexpected mixture controls or gauges'}
} elseif (($buttons.button -join ',') -cne '运二,运二,运一,退一,运二,运二' -or
    ($buttons.state.左 -join ',') -ne '9,9,8,9,7,5' -or ($buttons.state.右 -join ',') -ne '1,1,2,1,3,5') {
    throw 'unexpected stock controls or gauges'
}
[ordered]@{source="authored $profileName fixture; headless Godot, loopback Hub, Rust Agent";exe_sha256=$agentSha;
    hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;buttons=$buttons;observations=$observations;
    terminal=$v.status;agent_exit=$agentExit;game_exit=$origin.ExitCode;remote_moves=0;chat_deliveries=0}
