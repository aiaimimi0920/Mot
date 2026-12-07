# Staging only: keep the release board, rules, command, effect and SDK intact.
function Stage-Sokoban {
    Copy-Item "$Release/GodotSokoban" $game -Recurse
    $null=New-Item -ItemType Directory "$game/online"
    Copy-Item "$game/scripts/demo_lifecycle.gd" "$game/online/"
    Copy-Item "$PSScriptRoot/select_test_runtime.gd" "$game/online/"
    foreach($f in 'explicit_host.gd','registration_probe.gd','sokoban_player.gd'){Copy-Item "$PSScriptRoot/$f" "$game/scripts/"}
    if ($AdviceLimits){Copy-Item "$PSScriptRoot/sokoban_limits_player.gd" "$game/scripts/"}
    $player=if ($AdviceLimits){'scripts/sokoban_limits_player.gd'}else{'scripts/sokoban_player.gd'}
    foreach($edit in @(
        @{file='scripts/sokoban_connection.gd';old='extends "demo_game_connection.gd"';new='extends "explicit_host.gd"'},
        @{file='scenes/sokoban.tscn';old='scripts/sokoban_scene.gd';new=$player}
    )){
        $p="$game/$($edit.file)"
        $source=[IO.File]::ReadAllText($p)
        if (!$source.Contains($edit.old)){throw "Unexpected release file: $($edit.file)"}
        [IO.File]::WriteAllText($p,$source.Replace($edit.old,$edit.new),$utf8)
    }
}
function Test-Sokoban($first,$firstPrompt) {
    if ($first.suggestion -or !$first.chat_delivered -or $first.turn -ne 0){throw 'manual player control not respected'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $ready=View-TestFrame
    if (!$ready.suggestion.ticket -or !$ready.suggestion.reason -or $ready.turn -ne 0){throw 'no authorized board advice'}
    $repeat=View-TestFrame
    if ($repeat.chat_delivered -or $repeat.companion -or $repeat.suggestion.ticket -ne $ready.suggestion.ticket){throw 'repeat observation changed advice or spoke'}
    Expect-ControlError @{op='remember';key='style';value='quiet'} 'consent_required'
    if (Test-Path "$work/memory.sqlite"){throw 'unconsented persistence'}
    $null=Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})
    $action=Confirm-TestSuggestion $ready.suggestion.ticket
    $after=View-TestFrame
    if ($after.turn -ne 1){throw 'missing public move'}
    Decide 'revoke-session' @{session_id=$action.session}
    # Neither a cached draft nor local memory can stand in for a live grant.
    try {$null=Receive-Control (Send-Control @{op='memory'});throw 'revoked memory exposed'}
    catch {if ($_.Exception.Message -notin 'control: revoked','control: not_connected'){throw}}
    Expect-ControlError @{op='observe'} 'not_connected'
    Expect-ControlError @{op='confirm';ticket=$ready.suggestion.ticket} 'not_connected'
    $initialAgent=$agent.Id
    $agent.Kill();$agent.WaitForExit()
    Start-TestAgent
    $prompts=@($firstPrompt,(Open-TestSession))
    $m=Receive-Control (Send-Control @{op='memory'})
    $quiet=View-TestFrame
    if ($m.style -ne 'quiet' -or $quiet.companion -or $quiet.chat_delivered){throw 'consented quiet not restored'}
    $null=Receive-Control (Send-Control @{op='forget';key='style'})
    $middleAgent=$agent.Id
    Restart-TestAgent
    $prompts+=Open-TestSession
    $empty=Receive-Control (Send-Control @{op='memory'})
    $warm=View-TestFrame
    if ($null -ne $empty.style -or !$warm.chat_delivered -or $warm.turn -ne $quiet.turn){throw 'deleted preference not reset'}
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $effects=@($lines|Where-Object {$_.StartsWith('G2A_SOKOBAN_MOVE: ' )})
    if ($effects.Count -ne 1 -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'unexpected effects or audience'}
    $effect=$effects[0].Substring('G2A_SOKOBAN_MOVE: '.Length)|ConvertFrom-Json
    $count=@($lines|Where-Object {$_ -eq 'TRIAL_CHAT_PLAYER_ONLY'}).Count
    if (!$effect.execution_id -or $effect.direction -ne $ready.suggestion.choice -or $effect.world.moves -ne $after.turn -or $count -ne 2){throw 'game-side receipt or chat mismatch'}
    $second=Test-NextSokobanLevel $warm
    [ordered]@{source='headless-live';slot=$slot;method='#20';hub_pid=$hub.Id;godot_pid=$origin.Id;agent_pids=@($initialAgent,$middleAgent,$agent.Id);scope_prompts=$prompts;epoch=$ready.epoch;rev=$ready.rev;reason=$ready.suggestion.reason;direction=$effect.direction;turn_before=$ready.turn;turn_after=$after.turn;status=$after.status;execution_id=$effect.execution_id;receipt=$action.receipt;player_only_messages=$count;manual_staged=$true;revoked_blocked=$true;style_after_restart=$m.style;deleted_style_after_restart=$empty.style;second_level=$second}
}

function Test-NextSokobanLevel($prior) {
    # Preserve first-run markers. Restart the actual scene with the packaged level
    # selector; keep the same Hub, slot, runtime/epoch store and Agent process.
    foreach($name in 'registration.ready','player-command.fixture','stop.fixture'){
        [IO.File]::Move("$game/$name","$work/level1-$name")
    }
    $env2=$originEnv.Clone()
    $env2.G2A_SOKOBAN_LEVEL='2'
    $game2=Launch $Godot "--headless --path `"$game`" --log-file `"$work/level2.log`"" $env2 'level2'
    Wait-Until {
        if ($game2.HasExited -or (Test-Path "$game/registration.failed")){throw 'second level failed registration'}
        Test-Path "$game/registration.ready"
    } 'second level registration'
    $p=Open-TestSession
    $first=View-TestFrame
    if ($first.epoch -le $prior.epoch -or $first.turn -ne 0 -or $first.suggestion -or !$first.chat_delivered -or $first.companion.reason -ne 'first_public_view'){throw 'no fresh manual round'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $v=View-TestFrame
    if (!$prior.suggestion.ticket -or !$v.suggestion.ticket){throw 'missing ticket for round isolation check'}
    Expect-ControlError @{op='confirm';ticket=$prior.suggestion.ticket} 'invalid_confirmation'
    $a=Confirm-TestSuggestion $v.suggestion.ticket
    $after=View-TestFrame
    if ($after.turn -ne 1){throw 'second level did not advance'}
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$game2.WaitForExit(10000) -or $game2.ExitCode -ne 0){throw 'second level shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/level2.log")
    $effects=@($lines|Where-Object {$_.StartsWith('G2A_SOKOBAN_MOVE: ')})
    if ($effects.Count -ne 1 -or @($lines|Where-Object {$_ -eq 'TRIAL_CHAT_PLAYER_ONLY'}).Count -ne 1 -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'second level effects/chat mismatch'}
    $effect=$effects[0].Substring('G2A_SOKOBAN_MOVE: '.Length)|ConvertFrom-Json
    if (!$effect.execution_id -or $effect.direction -ne $v.suggestion.choice -or $effect.world.moves -ne $after.turn){throw 'second level effect mismatch'}
    @{godot_pid=$game2.Id;agent_pid=$agent.Id;epoch=$first.epoch;scope_prompt=$p;fresh_turn=$first.turn;old_ticket_rejected=$true;reason=$v.suggestion.reason;direction=$effect.direction;turn_after=$after.turn;receipt=$a.receipt;execution_id=$effect.execution_id;player_only_messages=1}
}
