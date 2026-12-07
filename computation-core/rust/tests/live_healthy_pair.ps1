# Positive path only. One player grant, one running Hub; only the opaque
# loopback transport is briefly interrupted. No commands during the outage.
function Test-HealthyPair {
    $uri=[uri]$pair.core_url
    if ($uri.Host -ne '127.0.0.1'){throw 'not a fixture Core endpoint'}
    $gate=Launch (Get-Command node.exe).Source "`"$PSScriptRoot/loopback_gate.mjs`" $($uri.Port)"
    if ((Gate-Line) -notmatch '^READY (\d+)$'){throw 'gate not ready'}
    $pair=@{core_url="http://127.0.0.1:$($Matches[1])";core_token=$pair.core_token}
    Start-TestAgent
    $grant=Open-TestSession
    $health=Resident-Health
    $sid=Recovery-ActiveSession
    if (!$grant -or !$sid -or $health.authorized -ne $true -or $health.lifecycle -ne 'active'){throw 'missing explicit active grant'}
    $first=View-TestFrame
    if ($first.status -ne 'Playing' -or $first.turn -ne 0 -or !$first.chat_delivered -or !$first.suggestion.ticket -or !$first.suggestion.explanation.Contains($first.suggestion.choice)){throw 'missing opening hint'}
    $before=Resident-Health
    Switch-Gate down
    Start-Sleep -Seconds 6
    Switch-Gate up
    Wait-Until {$h=Resident-Health;$h.authorized -eq $true -and $h.last_tick -eq 'observed' -and $h.tick_count -ge $before.tick_count+2} 'automatic observation after transport recovery'
    $restored=Resident-Health
    $same=View-TestFrame
    if ((Recovery-ActiveSession) -ne $sid -or (Pending scope_prompts) -or $same.epoch -ne $first.epoch -or $same.rev -ne $first.rev -or $same.delta -ne 'unchanged' -or $same.suggestion.ticket -ne $first.suggestion.ticket -or $same.chat_delivered){throw 'same-grant recovery mismatch'}
    $mid=Next-PlayerFrame $same
    $end=Next-PlayerFrame $mid
    if ($end.status -ne 'Lost' -or $end.turn -ne 2){throw 'no observed public terminal frame'}
    $card=(Receive-Control (Send-Control @{op='review_learning'})).proposal
    if (!$card.ticket -or $card.key -ne 'milestone' -or $card.value -ne 'shared_retry' -or $card.public_trial -ne '01-01' -or (Test-Path "$work/memory.sqlite*")){throw 'invalid pending review'}
    if (!(Receive-Control (Send-Control @{op='decide_learning';ticket=$card.ticket;approved=$true})).saved){throw 'approval failed'}
    $saved=Receive-Control (Send-Control @{op='memory'})
    if ($saved.milestone -ne 'shared_retry'){throw 'approved memory not visible'}
    if (!(Receive-Control (Send-Control @{op='forget';key='milestone'})).deleted){throw 'withdrawal failed'}
    $removed=Receive-Control (Send-Control @{op='memory'})
    if ($removed.PSObject.Properties.Name -notcontains 'milestone' -or $null -ne $removed.milestone){throw 'withdrawal not visible'}
    $agentExit=Stop-EpochCandidate
    $gate.StandardInput.WriteLine('stop');$gate.StandardInput.Flush()
    if (!$gate.WaitForExit(6000) -or $gate.ExitCode -ne 0){throw 'gate exit failed'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game exit failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    if (@($lines -match '^HINT_PLAYER_STEP ').Count -ne 2 -or @($lines -match '^TRIAL_EFFECT ').Count -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'unexpected game effects'}
    [ordered]@{source='headless Field Trials + loopback Hub + Rust; synthetic player';hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;exe_sha256=$agentSha;
        trial=$card.public_trial;explicit_grant=$true;health=$health.session;same_session_after_transport=$true;gate_down_seconds=6;ticks=@($before.tick_count,$restored.tick_count);
        public_revs=@($first.rev,$same.rev,$mid.rev,$end.rev);hint_reason=$first.suggestion.reason;opening_hint=$first.suggestion.explanation;repeat_chat=$same.chat_delivered;
        manual_steps=2;remote_moves=0;pending_db_files=0;approved=$saved.milestone;after_withdrawal=$removed.milestone;agent_exit=$agentExit;game_exit=$origin.ExitCode;gate_exit=$gate.ExitCode}
}
