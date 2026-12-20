# Isolated comparison on actual button presses. The public game
# state contains neither the event schedule nor the expected readings.
$profileName=$originEnv.MOT_TEST_RELEARN
$series=@{
    'relearn-spike'=@(16,15,14,12,11,10,9,8)
    'relearn-shift'=@(16,15,14,12,10,8,6,4)
    'relearn-wave'=@(16,15,14,12,11,9,8,6)
    'route-room'=@(15,13,11,10,9,8)
    'route-tight'=@(15,13,11,10,9,8)
    'route-proof'=@(16,14,12,10,9,8)
    'route-edge'=@(16,14,12,10,9,8,6)
    'route-cross'=@(16,14,12,10,9,8,5)
    'review-tie'=@(24,22,20,18,15,12,9,6,4)
    'review-switch'=@(24,22,20,18,15,12,10)
    'review-stay'=@(24,22,20,18,15,12,10)
    'review-other'=@(24,22,20,18,15,12,10)
    'review-drift'=@(24,22,20,18,15,12,8)
}
if (!$PaceUI -or !$HealthyPair -or !$ExplicitLoopback -or !$series.ContainsKey($profileName)) {
    throw 'requires a relearn profile in live.ps1 -ExplicitLoopback -HealthyPair -PaceUI'
}
$i=0
$script:notice=0
$script:click=0
Start-TestAgent
if (!(Open-TestSession)) {throw 'expected a fresh explicit fixture grant'}
$v=View-TestFrame
[IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
$null=Read-Pace mode $t.quiet
$observations=@()
$projections=@{2=13}
if ($profileName -ceq 'relearn-spike') { $projections[6]=8; $projections[7]=7 }
if ($profileName -ceq 'relearn-shift') { $projections[5]=6; $projections[6]=4 }
$route=$profileName -clike 'route-*'
$review=$profileName -clike 'review-*'
$relearn=$profileName -clike 'relearn-*'
$last=$series[$profileName].Count-1
$presses=@('微调') * $last
if ($review) {
    $presses[0]=$presses[1]=$presses[2]='蓄力'
    if ($profileName -cin 'review-switch','review-stay','review-other') {$presses[5]='蓄力'}
    if ($profileName -ceq 'review-tie') {$presses[7]='蓄力'}
    $projections=switch -CaseSensitive ($profileName) {
        'review-tie'    {@{5=9;6=6;7=4}}
        'review-switch' {@{5=10;6=7}}
        'review-stay'   {@{2=18;3=16;5=10;6=8}}
        'review-other'  {@{5=9;6=7}}
        'review-drift'  {@{5=9}}
    }
} elseif ($route) {
    $presses[0]=$presses[1]='蓄力'
    if ($profileName -cin 'route-room','route-tight') {$projections[2]=9}
    else {$presses[2]='蓄力'; $projections[2]=10}
    $projections[3]=8
    $projections[4]=7
    $preferred,$projections[5],$adjustments,$comparison = switch -CaseSensitive ($profileName) {
        'route-room'  {'微调';7;4;'每种调整至少观察了 3 次'}
        'route-tight' {'蓄力';6;2;'比「微调」开头少用 1 拍'}
        'route-proof' {'蓄力';6;2;'每种调整至少观察了 3 次'}
        default       {'微调';7;1;'2 种，换「蓄力」有 1 种'}
    }
    if ($profileName -ceq 'route-cross') {$presses[5]='蓄力'}
}
foreach ($turn in 0..$last) {
    if ($v.turn -ne $turn -or $v.status -ne 'Playing' -or $v.chat_delivered) {throw "unexpected frame: $turn"}
    $force=$series[$profileName][$turn]
    if ($force -eq 4 -or ($profileName -ceq 'route-edge' -and $turn -eq 6)) {
        if ($v.suggestion.choice -cne '起跳' -or $v.suggestion.reason -cne 'public_finish' -or !$v.suggestion.ticket) {
            throw 'measured platform not recognized'
        }
        $expected=$v.suggestion.explanation
    } else {
        if ($v.suggestion -or !$v.advice_explanation.Contains('力度')) {throw "action before measured target: $turn"}
        $expected=$v.advice_explanation
    }
    $note=[string]$v.observed_change
    if ($turn) {
        if (!$note) {throw "missing player evidence: $turn"}
        $expected+="`n"+$note
    } elseif ($note) {throw 'unexpected initial evidence'}
    if ($relearn -and $turn -eq 3 -and !$note.Contains('推算应为力度 13，实际为力度 12。已停止')) {throw 'expected immediate withdrawal'}
    if ($route -and $turn -eq 5 -and (!$note.Contains("以「$preferred」开头") -or
        !$note.Contains("共需 $adjustments 拍调整，另留 1 拍「起跳」") -or !$note.Contains($comparison))) {
        throw "unexpected route comparison: $note"
    }
    if ($profileName -ceq 'route-cross' -and $turn -eq 6 -and !$note.Contains('推算应为力度 6，实际为力度 5。已停止')) {
        throw "expected withdrawal below the platform: $note"
    }
    if ($review -and $turn -eq 6) {
        $checks=switch -CaseSensitive ($profileName) {
            'review-tie'    {'上拍「微调」的读数吻合';'以「微调」开头';'和「蓄力」开头的路线并列'}
            'review-switch' {'上拍「蓄力」的读数吻合';'以「微调」开头';'换「蓄力」就用完回合'}
            'review-stay'   {'上拍「蓄力」的读数吻合';'以「蓄力」开头';'每种调整至少观察了 4 次'}
            'review-other'  {'这拍按了「蓄力」';'没有验证上拍的「微调」';'以「微调」开头'}
            'review-drift'  {'推算应为力度 9，实际为力度 8。已停止'}
        }
        foreach ($check in $checks) {if (!$note.Contains($check)) {throw "missing review '$check': $note"}}
        if ($profileName -cin 'review-other','review-drift' -and $note.Contains('读数吻合')) {throw 'false confirmation'}
    }
    if ($review -and $turn -eq 7 -and (!$note.Contains('再按「微调」已推不出完整路线') -or !$note.Contains('以「蓄力」开头'))) {
        throw "stale preference: $note"
    }
    $forecast=$null
    if ($note -cmatch '下一拍预计为力度 (\d+)，') {$forecast=[int]$Matches[1]}
    if ($forecast -ne $projections[$turn] -or $note.Contains('预计') -ne ($null -ne $forecast)) {
        throw "wrong or premature estimate at ${turn}: $note"
    }
    if ($note.Contains('按新读数恢复估算') -ne ($relearn -and $turn -gt 3 -and $null -ne $forecast)) {
        throw "incorrect recovery explanation at ${turn}: $note"
    }
    Press-Pace Ask
    $ui=Read-Pace reply $expected
    if ($ui.reply -cne $expected) {throw "ask and observation disagree: $turn"}
    $observations+=[ordered]@{turn=$turn;rev=$v.rev;choice=$v.suggestion.choice;forecast=$forecast;label=$ui.reply}
    if ($turn -lt $last) {
        $priorRev=$v.rev
        $v=Next-PlayerFrame $v
        if ($v.rev -le $priorRev) {throw 'non-advancing frame'}
    }
}
if ((Pending queue_prompts) -or (Test-Path "$work/$profileName.sqlite*")) {throw 'unexpected submission or storage'}
$agentExit=Stop-EpochCandidate
[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
if (!$origin.WaitForExit(10000) -or $origin.ExitCode) {throw 'game exit failed'}
$lines=[IO.File]::ReadAllLines("$work/game.log")
$buttons=@($lines -cmatch '^GOAL_UI ' | ForEach-Object {$_.Substring(8) | ConvertFrom-Json})
if (($buttons.turn -join ',') -ne (1..$last -join ',') -or ($buttons.button -join ',') -cne ($presses -join ',') -or
    ($buttons.state.力 -join ',') -ne ($series[$profileName][1..$last] -join ',') -or
    @($lines -match '^HINT_PLAYER_STEP ').Count -ne $last -or @($lines -match '^TRIAL_(CHAT|EFFECT|TRANSPORT_FAILURE)|SCRIPT ERROR').Count) {
    throw 'wrong controls, visible readings or delivery side effects'
}
# Only score forecasts followed by another real click. The spike profile's
# final projection is intentionally left unscored.
foreach ($row in $observations) {
    if ($relearn -and $row.turn -gt 3 -and $row.turn -lt $last -and $null -ne $row.forecast -and
        $buttons[$row.turn].state.力 -ne $row.forecast) {throw 'post-recovery prediction missed its next reading'}
}
[ordered]@{source="authored $profileName; headless Godot, loopback Hub, Rust Agent";exe_sha256=$agentSha;
    hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;buttons=$buttons;observations=$observations;
    terminal=$v.status;agent_exit=$agentExit;game_exit=$origin.ExitCode;remote_moves=0;chat_deliveries=0}
