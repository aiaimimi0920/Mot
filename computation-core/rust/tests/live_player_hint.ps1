# The fixture player's clicks are independent of the Agent's choice or ticket.
function Next-PlayerFrame($old) {
    [IO.File]::WriteAllText("$game/player-step-$($old.turn)",'',$utf8)
    $next=View-TestFrame
    for ($i=0;$next.turn -eq $old.turn -and $i -lt 3;$i++){
        Start-Sleep -Milliseconds 1150
        $next=View-TestFrame
    }
    if ($next.turn -ne $old.turn+1 -or $next.epoch -ne $old.epoch){throw 'visible player button did not advance board'}
    $next
}
function Refuse-Hint($v){
    if (!$v.suggestion.ticket -or !$v.suggestion.explanation.Contains($v.suggestion.choice)){throw 'missing concrete optional hint'}
    if (!(Receive-Control (Send-Control @{op='decline';ticket=$v.suggestion.ticket})).declined){throw 'refusal failed'}
    $same=View-TestFrame
    if ($same.turn -ne $v.turn -or $same.suggestion -or $same.chat_delivered){throw 'repeated declined suggestion'}
}
function Test-PlayerHint {
    Start-TestAgent
    $grant=Open-TestSession
    $first=View-TestFrame
    if (!$grant -or !$first.chat_delivered -or $first.turn -ne 0 -or $first.suggestion.reason -ne 'public_calibration' -or $first.suggestion.explanation -ne $first.companion.text){throw 'opening chat missing public calibration evidence'}
    if ($UnifiedCandidate){
        # Warm, before rejection or mute. No controller observations during the dwell.
        $before=Resident-Health
        $watch=[Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds 16
        $after=Resident-Health
        if ($after.tick_count -lt $before.tick_count+3 -or $after.last_tick -ne 'observed' -or $after.session -ne 'authorized'){throw 'resident did not observe the idle board'}
        $dwell=@{milliseconds=$watch.ElapsedMilliseconds;ticks=@($before.tick_count,$after.tick_count);rev=$first.rev;turn=$first.turn}
    }
    $repeat=View-TestFrame
    if ($repeat.delta -ne 'unchanged' -or $repeat.chat_delivered -or $repeat.suggestion.ticket -ne $first.suggestion.ticket){throw 'duplicate chat or card'}
    if ($UnifiedCandidate -and ($repeat.epoch -ne $first.epoch -or $repeat.rev -ne $first.rev -or $repeat.turn -ne $first.turn -or $repeat.companion)){throw 'idle board or message changed'}
    Refuse-Hint $first
    $second=Next-PlayerFrame $first
    if ($second.chat_delivered -or $second.suggestion.reason -ne 'public_reference' -or $second.suggestion.choice -eq $first.suggestion.choice -or $second.suggestion.explanation -eq $first.suggestion.explanation){throw 'second public frame unchanged or unsolicited'}
    Refuse-Hint $second
    $a=Next-PlayerFrame $second
    $b=Next-PlayerFrame $a
    foreach ($v in $a,$b){if ($v.status -ne 'Playing' -or $v.suggestion -or $v.companion){throw "expected playing board in backoff at turn $($v.turn): $($v.status)"}}
    if (!(Receive-Control (Send-Control @{op='mute_round'})).muted){throw 'mute failed'}
    # Wait beyond the normal voice cooldown so the last silence is not vacuous.
    Start-Sleep -Seconds 13
    $last=Next-PlayerFrame $b
    if (!$last.suggestion.ticket -or $last.chat_delivered -or $last.companion){throw "expected available card but no speech after backoff: $($last.status)"}
    $exit=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $sha=[Security.Cryptography.SHA256]::Create()
    try {$digest=[BitConverter]::ToString($sha.ComputeHash($utf8.GetBytes($first.suggestion.explanation))).Replace('-','').ToLowerInvariant()}finally{$sha.Dispose()}
    if (@($lines -match '^HINT_LABEL ').Count -ne 1 -or $lines -notcontains "HINT_LABEL $digest" -or
        @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1 -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE' -or
        @($lines -match '^TRIAL_EFFECT ').Count -ne 0 -or @($lines -match '^HINT_PLAYER_STEP ').Count -ne 4){throw 'unexpected label, messages or game effects'}
    if (Test-Path "$work/memory.sqlite*"){throw 'unexpected memory'}
    [ordered]@{source='headless Godot UI + isolated Hub + Rust';trial='08-09';exe_sha256=$agentSha;warm_idle=$dwell;
        hints=@($first.suggestion.explanation,$second.suggestion.explanation,$last.suggestion.explanation);reasons=@($first.suggestion.reason,$second.suggestion.reason,$last.suggestion.reason);
        public_revs=@($first.rev,$second.rev,$a.rev,$b.rev,$last.rev);declined_turns=@($first.turn,$second.turn);backoff_turns=@($a.turn,$b.turn);
        muted_card_turn=$last.turn;visible_label_sha256=$digest;player_only_messages=1;player_clicks=4;remote_moves=0;memory_files=0;
        agent_exit=$exit;game_exit=$origin.ExitCode}
}
