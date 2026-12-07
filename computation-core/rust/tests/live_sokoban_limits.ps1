function Test-LimitsManual($phase,$moves){
    [IO.File]::WriteAllText("$game/manual-$phase.fixture",'',$utf8)
    Wait-Until {Test-Path "$game/registration.manual$phase"} 'local player moves'
    $v=View-TestFrame
    # The marker acknowledges the local keys, not the last Hub sync. Only poll
    # public observations; never repeat the input or the request.
    for ($i=0;$i -lt 8 -and $v.turn -lt $moves;$i++){$v=View-TestFrame}
    if ($v.turn -ne $moves -or $v.suggestion -or $v.stop_reason){throw 'manual board or grant mismatch'}
    [IO.File]::WriteAllText("$game/ask-$($phase+1).fixture",'',$utf8)
    $next=View-TestFrame
    for ($i=0;$i -lt 8 -and $next.rev -eq $v.rev;$i++){$next=View-TestFrame}
    if ($next.rev -le $v.rev -or $next.turn -ne $moves -or $next.epoch -ne $v.epoch){throw 'no fresh player request'}
    $next
}
function Test-LimitsSilence($v,$reason){
    if ($v.suggestion -or !$v.advice_explanation -or $v.stop_reason -ne $reason -or $v.status -ne 'Playing'){throw "expected $reason, got $($v.stop_reason)"}
    Start-Sleep -Milliseconds 5500
    $repeat=View-TestFrame
    if ($repeat.rev -ne $v.rev -or $repeat.stop_reason -ne $reason -or $repeat.suggestion -or $repeat.companion -or $repeat.chat_delivered -or (Pending queue_prompts)){throw 'stop replay or queue'}
    Expect-ControlError @{op='receipt'} 'no_pending_queue'
}
function Test-SokobanLimits($first,$prompt){
    if (!$prompt -or !$first.chat_delivered -or $first.turn -ne 0 -or $first.suggestion){throw 'unexpected manual opening'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $limited=View-TestFrame
    Test-LimitsSilence $limited 'search_budget_reached'
    $fresh=Test-LimitsManual 0 6
    if (!$fresh.suggestion.ticket -or !$fresh.advice_explanation -or $fresh.stop_reason -or $fresh.epoch -ne $first.epoch){throw 'no recovery on changed board'}
    # Never confirm it. The synthetic player chooses another path in manual mode.
    $corner=Test-LimitsManual 2 14
    Test-LimitsSilence $corner 'box_in_non_goal_corner'
    if ($corner.epoch -ne $first.epoch){throw 'game restarted'}
    Expect-ControlError @{op='confirm';ticket=$fresh.suggestion.ticket} 'no_suggestion'
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    foreach ($mark in 'SOKOBAN_NOTICE budget','SOKOBAN_NOTICE corner','SOKOBAN_LOCAL_MOVES 6','SOKOBAN_LOCAL_MOVES 14'){
        if (@($lines|Where-Object {$_ -eq $mark}).Count -ne 1){throw "bad game-side count: $mark"}
    }
    if (@($lines|Where-Object {$_ -like 'G2A_SOKOBAN_MOVE:*' -or $_ -eq 'TRIAL_CHAT_WRONG_AUDIENCE'}).Count -or @($lines|Where-Object {$_ -eq 'TRIAL_CHAT_PLAYER_ONLY'}).Count -ne 3 -or (Test-Path "$work/memory.sqlite")){throw 'unexpected remote effect, chat or persistence'}
    [ordered]@{source='headless-live';level=2;epoch=$first.epoch;scope_prompt=$prompt;hub_pid=$hub.Id;godot_pid=$origin.Id;agent_pid=$agent.Id;search_states=32;initial_stop=$limited.stop_reason;recovered_turn=$fresh.turn;recovered_rev=$fresh.rev;recovered_advice=$fresh.suggestion.choice;final_turn=$corner.turn;final_stop=$corner.stop_reason;budget_notices=1;corner_notices=1;remote_effects=0;player_only_messages=3}
}
