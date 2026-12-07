# The synthetic player approves one current ticket at a time. No fixture
# directions, solution file, effect log or world object are inputs to the Agent.
function Test-SokobanWin($first,$scopePrompt) {
    if (!$scopePrompt -or $first.suggestion -or !$first.chat_delivered -or $first.turn -ne 0){throw 'invalid manual opening'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $v=View-TestFrame
    $steps=@()
    while ($v.status -eq 'Playing'){
        if ($steps.Count -ge 48 -or !$v.suggestion.ticket){throw "no safe next step at turn $($v.turn): $($v.stop_reason)"}
        $a=Confirm-TestSuggestion $v.suggestion.ticket
        $next=View-TestFrame
        if (!$a.prompt -or $next.turn -ne $v.turn+1 -or $next.epoch -ne $v.epoch -or $next.rev -le $v.rev){throw 'receipt did not advance this public frame'}
        $steps+=[ordered]@{turn=$v.turn;rev=$v.rev;reason=$v.suggestion.reason;direction=$v.suggestion.choice;player_confirmed=$true;session=$a.session;receipt=$a.receipt}
        $v=$next
    }
    if ($steps.Count -lt 2 -or $v.status -ne 'Won' -or $v.suggestion -or $v.chat_error){throw 'missing public terminal observation'}
    $repeat=View-TestFrame
    if ($repeat.status -ne 'Won' -or $repeat.companion -or $repeat.chat_delivered -or $repeat.suggestion){throw 'terminal replay'}
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $effects=@($lines|Where-Object {$_.StartsWith('G2A_SOKOBAN_MOVE: ')})
    $wins=@($lines|Where-Object {$_.StartsWith('SOKOBAN_CELEBRATION ')})
    if ($effects.Count -ne $steps.Count -or $wins.Count -ne 1 -or $wins[0] -ne "SOKOBAN_CELEBRATION $($v.turn)" -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'effect count or victory message mismatch'}
    for ($i=0;$i -lt $steps.Count;$i++){
        $e=$effects[$i].Substring('G2A_SOKOBAN_MOVE: '.Length)|ConvertFrom-Json
        if (!$e.execution_id -or $e.direction -ne $steps[$i].direction -or $e.world.moves -ne $i+1 -or $e.world.won -ne ($i -eq $steps.Count-1)){throw "Godot effect mismatch: step $i"}
        $steps[$i].execution_id=$e.execution_id
    }
    if (@($steps|ForEach-Object {$_.receipt.queue_id}|Select-Object -Unique).Count -ne $steps.Count -or @($steps|ForEach-Object {$_.execution_id}|Select-Object -Unique).Count -ne $steps.Count){throw 'duplicate queue or effect'}
    if (Test-Path "$work/memory.sqlite"){throw 'unexpected persistence'}
    [ordered]@{source='headless-live';slot=$slot;level=1;hub_pid=$hub.Id;godot_pid=$origin.Id;agent_pid=$agent.Id;epoch=$v.epoch;scope_prompt=$scopePrompt;status=$v.status;turns=$v.turn;celebrations=$wins.Count;repeat_silent=$true;steps=$steps}
}
