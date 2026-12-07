function Gate-Line {
    $line=$gate.StandardOutput.ReadLineAsync()
    if (!$line.Wait(5000) -or !$line.Result){throw 'transport gate did not acknowledge'}
    $line.Result
}
function Switch-Gate($mode) {
    $gate.StandardInput.WriteLine($mode);$gate.StandardInput.Flush()
    if ((Gate-Line) -ne $mode){throw 'wrong gate acknowledgement'}
}
function Resident-Health { Receive-Control (Send-Control @{op='health'}) }
function Test-ResidentRecovery {
    $uri=[uri]$pair.core_url
    if ($uri.Host -ne '127.0.0.1'){throw 'not an isolated Core endpoint'}
    $gate=Launch (Get-Command node.exe).Source "`"$PSScriptRoot/loopback_gate.mjs`" $($uri.Port)"
    if ((Gate-Line) -notmatch '^READY (\d+)$'){throw 'gate not listening'}
    $pair=@{core_url="http://127.0.0.1:$($Matches[1])";core_token=$pair.core_token}
    Start-TestAgent
    $idle=Resident-Health
    if ($idle.lifecycle -ne 'idle'){throw 'expected idle before open'}
    $grant=Open-TestSession
    $first=View-TestFrame
    if (!$grant -or !$first.chat_delivered){throw 'missing initial welcome or grant'}
    $action=Confirm-TestSuggestion $first.suggestion.ticket
    $after=View-TestFrame
    if ($after.turn -eq $first.turn){Start-Sleep -Milliseconds 1150;$after=View-TestFrame}
    if ($after.turn -ne 1 -or !$action.session){throw 'approved move did not advance'}
    Switch-Gate down
    Wait-Until { $h=Resident-Health; $h.lifecycle -eq 'fault' -and $h.session -eq 'unverified' -and $h.last_tick -eq 'fault' } 'resident tick detects broken Core route'
    $offline=Resident-Health
    Expect-ControlError @{op='observe'} 'outcome_unknown'
    if ((Recovery-ActiveSession) -ne $action.session){throw 'first outage changed grant'}
    Switch-Gate up
    Wait-Until {$h=Resident-Health;$h.session -eq 'authorized' -and $h.last_tick -eq 'observed' -and $h.tick_count -gt $offline.tick_count} 'resident observation resumes'
    $recovered=Resident-Health
    $same=View-TestFrame
    if ((Recovery-ActiveSession) -ne $action.session -or $same.epoch -ne $after.epoch -or $same.rev -ne $after.rev -or $same.delta -ne 'unchanged' -or $same.chat_delivered){throw 'same-grant recovery replayed or changed frame'}
    Switch-Gate down
    Decide 'revoke-session' @{session_id=$action.session}
    if ((Resident-Health).session -ne 'unverified'){throw 'partition cannot verify grant'}
    Switch-Gate up
    Wait-Until {(Resident-Health).lifecycle -eq 'grant_lost'} 'revocation visible'
    $lost=Resident-Health
    Wait-Until {$h=Resident-Health;$h.tick_count -gt $lost.tick_count -and $h.last_tick -eq 'idle'} 'idle after grant loss'
    Expect-ControlError @{op='observe'} 'not_connected'
    if ((Recovery-ActiveSession) -or (Pending scope_prompts) -or (Pending queue_prompts)){throw 'unexpected session, grant request or queue'}
    $nextGrant=Open-TestSession
    $newSession=Recovery-ActiveSession
    $fresh=View-TestFrame
    if (!$nextGrant -or $nextGrant -eq $grant -or !$newSession -or $newSession -eq $action.session -or
        $fresh.rev -ne $same.rev -or $fresh.epoch -ne $same.epoch -or $fresh.turn -ne $same.turn -or
        !$fresh.suggestion.ticket -or $fresh.chat_delivered -or $fresh.companion){throw 'fresh authorized baseline mismatch'}
    $regranted=Resident-Health
    if ($regranted.lifecycle -ne 'active' -or $regranted.session -ne 'authorized'){throw 'regrant not healthy'}
    $agentExit=Stop-EpochCandidate
    $gate.StandardInput.WriteLine('stop');$gate.StandardInput.Flush()
    if (!$gate.WaitForExit(6000) -or $gate.ExitCode -ne 0){throw 'gate shutdown failed'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    if (@($lines -match '^TRIAL_EFFECT ').Count -ne 1 -or @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1 -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'replayed move or chat'}
    if (Test-Path "$work/memory.sqlite*"){throw 'unexpected memory files'}
    [ordered]@{source='real Field Trials + Hub; TCP gate on Core path';exe_sha256=$agentSha;
        health=@($idle.lifecycle,$offline.lifecycle,$recovered.lifecycle,$lost.lifecycle,$regranted.lifecycle);ticks=@($offline.tick_count,$recovered.tick_count);
        sessions=@($action.session,$newSession);scope_prompts=@($grant,$nextGrant);same_session_after_transport=$true;
        epoch=$fresh.epoch;revs=@($after.rev,$same.rev,$fresh.rev);turns=@($after.turn,$same.turn,$fresh.turn);queue_receipt=$action.receipt;
        approved_moves=1;game_effects=1;player_only_messages=1;memory_files=0;agent_exit=$agentExit;game_exit=$origin.ExitCode;gate_exit=$gate.ExitCode}
}
