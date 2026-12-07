function Test-SokobanDetour($first,$scopePrompt) {
    if (!$scopePrompt -or $first.suggestion -or !$first.chat_delivered -or $first.turn -ne 0){throw 'invalid manual opening'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $opening=View-TestFrame
    $action=Confirm-TestSuggestion $opening.suggestion.ticket
    $offer=View-TestFrame
    if ($offer.turn -ne 1 -or !$offer.suggestion.ticket -or $offer.suggestion.choice -eq 'right'){throw 'missing distinct alternative'}
    $ack=Receive-Control (Send-Control @{op='decline';ticket=$offer.suggestion.ticket})
    if (!$ack.declined){throw 'decline not acknowledged'}
    Expect-ControlError @{op='confirm';ticket=$offer.suggestion.ticket} 'no_suggestion'
    # Span at least one autonomous tick while the same board stays playable.
    Start-Sleep -Milliseconds 5500
    $still=View-TestFrame
    if ($still.turn -ne 1 -or $still.suggestion -or $still.companion -or $still.chat_delivered -or (Pending queue_prompts)){throw 'declined advice repeated'}
    [IO.File]::WriteAllText("$game/takeover.fixture",'',$utf8)
    Wait-Until {Test-Path "$game/registration.manual"} 'Godot manual move after stop acknowledgement'
    $manual=View-TestFrame
    if ($manual.turn -ne 2 -or $manual.rev -le $offer.rev -or $manual.suggestion -or $manual.chat_delivered){throw 'manual control not respected'}
    [IO.File]::WriteAllText("$game/resume-advice.fixture",'',$utf8)
    $fresh=View-TestFrame
    if ($fresh.epoch -ne $offer.epoch -or $fresh.turn -ne 2 -or $fresh.rev -le $manual.rev -or !$fresh.suggestion.ticket -or $fresh.suggestion.ticket -eq $offer.suggestion.ticket -or $fresh.suggestion.choice -eq $offer.suggestion.choice -or $fresh.suggestion.reason -ne 'first_step_on_visible_goal_route' -or $fresh.companion -or $fresh.chat_delivered){throw 'missing fresh, non-pressuring advice'}
    Expect-ControlError @{op='confirm';ticket=$offer.suggestion.ticket} 'invalid_confirmation'
    Expect-ControlError @{op='receipt'} 'no_pending_queue'
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $effects=@($lines|Where-Object {$_.StartsWith('G2A_SOKOBAN_MOVE: ')})
    $local=@($lines|Where-Object {$_.StartsWith('SOKOBAN_MANUAL ')})
    if ($effects.Count -ne 1 -or $local.Count -ne 1 -or $local[0] -ne 'SOKOBAN_MANUAL right 2' -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE' -or @($lines|Where-Object {$_ -eq 'TRIAL_CHAT_PLAYER_ONLY'}).Count -ne 1){throw 'unexpected execution or chat count'}
    $effect=$effects[0].Substring('G2A_SOKOBAN_MOVE: '.Length)|ConvertFrom-Json
    if (!$effect.execution_id -or $effect.world.moves -ne 1 -or $effect.direction -ne $opening.suggestion.choice -or (Test-Path "$work/memory.sqlite")){throw 'opening effect or persistence mismatch'}
    [ordered]@{source='headless-live';level=1;epoch=$fresh.epoch;session=$action.session;scope_prompt=$scopePrompt;opening_receipt=$action.receipt;opening_execution=$effect.execution_id;declined_turn=$offer.turn;declined_rev=$offer.rev;declined_choice=$offer.suggestion.choice;manual_choice='right';manual_turn=$manual.turn;manual_rev=$manual.rev;fresh_rev=$fresh.rev;fresh_choice=$fresh.suggestion.choice;fresh_reason=$fresh.suggestion.reason;stale_ticket_rejected=$true;remote_effects=1;manual_effects=1;chats_after_decline=0}
}
