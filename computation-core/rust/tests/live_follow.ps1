# Driven by the answer the player can actually read. No confirm, fallback click
# or extra move to reveal how the game would have settled a suspended plan.
$profileName=$followCase
$i=0
$script:notice=0
$script:click=0
Start-TestAgent
if (!(Open-TestSession)) {throw 'expected isolated fixture grant'}
$v=View-TestFrame
[IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
$null=Read-Pace mode $t.quiet
$observations=@()
$tickets=@()
while ($v.status -ceq 'Playing') {
    $turn=$tickets.Count
    if ($v.turn -ne $turn -or $turn -ge 12 -or $v.chat_delivered) {throw "unexpected follow frame $turn"}
    if ($v.suggestion) {
        if (!$v.suggestion.choice -or !$v.suggestion.reason -or !$v.suggestion.ticket -or
            $tickets -ccontains $v.suggestion.ticket) {throw "invalid card at $turn"}
        $expected=$v.suggestion.explanation
    } else {
        $expected=$v.advice_explanation
    }
    if ([string]::IsNullOrWhiteSpace($expected)) {throw "missing advice at $turn"}
    if ($v.observed_change) {$expected+="`n"+$v.observed_change}
    Press-Pace Ask
    $ui=Read-Pace reply $expected
    if ($ui.reply -cne $expected) {throw "ask and observation disagree at $turn"}
    $observations+=[ordered]@{turn=$turn;rev=$v.rev;choice=$v.suggestion.choice;reason=$v.suggestion.reason;label=$ui.reply}
    if (!$v.suggestion) {break}
    $tickets+=$v.suggestion.ticket
    $prev=$v.rev
    $v=Next-PlayerFrame $v
    if ($v.rev -le $prev) {throw 'stale follow frame'}
}
if ($v.status -cnotin 'Won','Lost','Playing' -or $v.turn -ne $tickets.Count -or $v.suggestion -or
    $v.chat_delivered -or (Pending queue_prompts) -or (Test-Path "$work/$profileName.sqlite*")) {
    throw 'unexpected terminal state or side effect'
}
$agentExit=Stop-EpochCandidate
[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
if (!$origin.WaitForExit(10000) -or $origin.ExitCode) {throw 'game exit failed'}
$lines=[IO.File]::ReadAllLines("$work/game.log")
$buttons=@($lines -cmatch '^GOAL_UI ' | ForEach-Object {$_.Substring(8) | ConvertFrom-Json})
$frames=@($lines -cmatch '^FOLLOW_FRAME ' | ForEach-Object {$_.Substring(13) | ConvertFrom-Json})
if ($buttons.Count -ne $tickets.Count -or $frames.Count -ne $buttons.Count+1 -or
    @($lines -cmatch '^HINT_PLAYER_STEP ').Count -ne $buttons.Count -or
    @($lines -cmatch '^PACE_BUSY').Count -ne $observations.Count -or
    @($lines -cmatch '^PACE_ASK_MS ').Count -ne $observations.Count -or
    @($lines -match '^TRIAL_(CHAT|EFFECT|TRANSPORT_FAILURE)|SCRIPT ERROR').Count) {
    throw 'wrong number of clicks, observations, UI requests or side effects'
}
foreach ($n in 0..$buttons.Count) {
    $frame=$frames[$n]
    $status=if ($n -lt $buttons.Count) {'playing'} else {$v.status.ToLowerInvariant()}
    if ($frame.turn -ne $n -or $frame.status -cne $status -or $frame.remaining -ne $frames[0].remaining-$n) {
        throw "game and Agent disagree at $n"
    }
    if (!$n) {continue}
    $press=$buttons[$n-1]
    if ($press.turn -ne $n -or $press.button -cne $observations[$n-1].choice -or
        $press.button -cnotin $frames[$n-1].legal -or
        ($press.state|ConvertTo-Json -Compress) -cne ($frame.state|ConvertTo-Json -Compress)) {
        throw "suggestion and settled click disagree at $n"
    }
}
# Supplemental stall controls are not part of the 20-case win-rate denominator.
if ($stallControl) {
    $probe=$followCase -ceq 'pair-stuck' -and $followBuild -ceq 'current'
    $expectedClicks=if ($probe) {3} else {2}
    if ($v.status -cne 'Playing' -or $buttons.Count -ne $expectedClicks -or
        $observations.Count -ne $expectedClicks+1 -or $observations[-1].choice -or
        !$observations[-1].label.Contains('替代路线') -or
        @($buttons | Where-Object {$_.button -cne '青键' -or $_.state.暖 -ne 0 -or $_.state.湿 -ne 0}).Count -or
        ($probe -and $observations[2].reason -cne 'public_goal_retry')) {
        throw 'wrong stall boundary or repeated probe'
    }
}
if ($lampControl -and $followBuild -ceq 'current') {
    if ($v.status -cne 'Playing' -or $buttons.Count -ne 1 -or $buttons[0].button -cne '观灯' -or
        $observations.Count -ne 2 -or $observations[0].reason -cne 'public_phase_sample' -or
        $observations[1].choice -or !$observations[1].label.Contains('判定时点') -or
        $observations[1].label.Contains('净变化') -or
        !$observations[1].label.Contains("当前读灯是 $($frames[1].state.读灯)")) {
        throw 'missing first sample or unsafe phase fallback'
    }
}
# Include the staged SDK, game rules, panel and synthetic player, not run-specific files.
$sources=Get-ChildItem -LiteralPath $game -Filter '*.gd' -File -Recurse | Sort-Object FullName | ForEach-Object {
    [IO.Path]::GetRelativePath($game,$_.FullName)+':'+(Get-FileHash -LiteralPath $_.FullName).Hash
}
$fixtureSha=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($utf8.GetBytes(($sources -join "`n"))))
$outcome=if ($v.status -ceq 'Playing') {'Hold'} else {$v.status}
[ordered]@{schema='mot.follow.v1';profile=$profileName;build=$followBuild;seed=42;
    source='headless Godot UI follower, loopback Hub, Rust Agent';exe_sha256=$agentSha;
    hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;godot_sha256=(Get-FileHash $origin.StartInfo.FileName).Hash;
    fixture_sha256=$fixtureSha;frames=$frames;observations=$observations;buttons=$buttons;
    terminal=$v.status;outcome=$outcome;agent_exit=$agentExit;game_exit=$origin.ExitCode;
    remote_moves=0;chat_deliveries=0}
