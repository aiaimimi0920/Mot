# Dot-sourced into the isolated live.ps1 / Test-PaceUI fixture.
if (!$PaceUI -or !$HealthyPair -or !$ExplicitLoopback -or $originEnv.MOT_TEST_STEPS -ne '1') {
    throw 'Use live.ps1 -ExplicitLoopback -HealthyPair -PaceUI with MOT_TEST_PACE_PROFILE=player-steps'
}
$profileName='steps'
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
foreach ($turn in 1..4) {
    $v=Next-PlayerFrame $v
    if ($v.turn -ne $turn -or $v.chat_delivered) {throw "unexpected turn or delivery: $turn"}
    if ($turn -lt 4) {
        $check=@('','净变化：水 +1','每次净变化：水 +1','净变化不一致')[$turn]
        if (!$v.suggestion.ticket -or !$v.observed_change.Contains("$turn 次") -or !$v.observed_change.Contains($check)) {
            throw "incorrect whole-turn evidence: $turn"
        }
        $expected=$v.suggestion.explanation+"`n"+$v.observed_change
    } else {
        if ($v.suggestion -or !$v.advice_explanation.Contains('连续两次')) {throw 'repeated fallback was not withheld'}
        $expected=$v.advice_explanation
    }
    Press-Pace Ask
    $ui=Read-Pace reply $expected
    if ($ui.reply -cne $expected) {throw "display does not match local explanation: $turn"}
    $observations+=[ordered]@{turn=$turn;offered=[bool]$v.suggestion;label=$ui.reply}
}
if ((Pending queue_prompts) -or (Test-Path "$work/steps.sqlite*")) {throw 'unexpected proposal or storage'}
$agentExit=Stop-EpochCandidate
[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
if (!$origin.WaitForExit(10000) -or $origin.ExitCode) {throw 'game exit failed'}
$lines=[IO.File]::ReadAllLines("$work/game.log")
$buttons=@($lines -cmatch '^STEP_UI ' | ForEach-Object {$_.Substring(8) | ConvertFrom-Json})
if ($buttons.Count -ne 4 -or ($buttons.turn -join ',') -ne '1,2,3,4' -or ($buttons.water -join ',') -ne '3,4,4,4' -or
    @($buttons.button | Select-Object -Unique).Count -ne 1 -or @($lines -match '^HINT_PLAYER_STEP ').Count -ne 4 -or
    @($lines -match '^TRIAL_(CHAT|EFFECT)|SCRIPT ERROR').Count) {throw 'unexpected player controls, values or remote effects'}
foreach ($row in $observations) {
    if (!$row.label.Contains("「$($buttons[0].button)」")) {throw 'wrong player button'}
}
[ordered]@{source='authored whole-turn fixture; headless Godot, loopback Hub, Rust Agent';exe_sha256=$agentSha;
    hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;buttons=$buttons;observations=$observations;
    agent_exit=$agentExit;game_exit=$origin.ExitCode;remote_moves=0;chat_deliveries=0}
