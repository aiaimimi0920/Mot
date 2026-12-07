# One owned process is killed without stdin shutdown. Never search processes
# by name. Only copy out states/counters from this synthetic fixture.
function Ledger-Prompt($view) {
    Start-Sleep -Milliseconds 1150
    $call=Send-Control @{op='confirm';ticket=$view.suggestion.ticket}
    Wait-Until {$call.task.IsCompleted -or (Pending queue_prompts)} 'real player queue prompt'
    $rows=@(Pending queue_prompts)
    if ($rows.Count -ne 1 -or !$rows[0].queue_digest -or !$rows[0].fingerprint){throw 'missing unique real queue prompt'}
    @{call=$call;prompt=$rows[0]}
}
function Ledger-Queues($data,$ids) {
    $result=[ordered]@{}
    foreach($k in $ids.Keys){
        $key=$ids[$k]
        $q=$data.queues.PSObject.Properties[$key].Value
        if (!$q -or "$($q.session_id)|$($q.queue_id)" -ne $key -or @($q.step_receipts).Count -ne 1){throw "missing ledger queue: $k"}
        $result[$k]=@{session=$q.session_id;id=$q.queue_id;state=$q.state;step=$q.step_receipts[0].state;approved=[bool]$q.approved_digest}
    }
    $result
}
function Ledger-DbFacts {
    # Read-only against the synthetic DB. Return counts only, never namespaces.
    $raw=& (Get-Command node.exe).Source "$PSScriptRoot/ledger_db_counts.cjs" "$work/memory.sqlite"
    if ($LASTEXITCODE -ne 0){throw 'read-only SQLite check failed'}
    $counts=$raw|ConvertFrom-Json
    if($counts.total -ne 1 -or $counts.quiet -ne 1 -or $counts.warm -ne 0){throw 'unexpected persisted facts'}
    $counts
}
function Test-LedgerCrash {
    Start-TestAgent
    $sha=$agentSha
    if (!$UnifiedCandidate -and $sha -ne 'CCC2EDC4F5F95711A0FCAAFAC04A8D045A84E6E22D1C818568094AF4059CB868'){throw 'wrong frozen candidate'}
    $grant1=Open-TestSession
    $first=View-TestFrame
    if (!$grant1 -or !$first.chat_delivered -or $first.turn -ne 0){throw 'no initial welcome'}
    Expect-ControlError @{op='remember';key='style';value='warm'} 'consent_required'
    if (Test-Path "$work/memory.sqlite*"){throw 'database created before consent'}
    if (!(Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})).saved){throw 'save failed'}
    $dbBefore=Ledger-DbFacts
    $deny=Ledger-Prompt $first
    $p=$deny.prompt
    Decide 'decide-queue' @{session_id=$p.session_id;queue_id=$p.queue_id;queue_digest=$p.queue_digest;fingerprint=$p.fingerprint;approved=$false}
    try {$null=Receive-Control $deny.call;throw 'expected player denial'}
    catch {if($_.Exception.Message -ne 'control: declined'){throw}}
    $null=Receive-Control (Send-Control @{op='close'})
    $grant2=Open-TestSession
    $approved=Confirm-TestSuggestion (View-TestFrame).suggestion.ticket
    $after=View-TestFrame
    if ($after.turn -eq 0){Start-Sleep -Milliseconds 1150;$after=View-TestFrame}
    if (!$grant2 -or $after.turn -ne 1){throw 'approved move not observed'}
    $waiting=Ledger-Prompt $after
    $sid=$approved.session
    if ($waiting.prompt.session_id -ne $sid){throw 'pending session mismatch'}
    $ids=[ordered]@{denied="$($p.session_id)|$($p.queue_id)";approved="$sid|$($approved.receipt.queue_id)";pending="$sid|$($waiting.prompt.queue_id)"}
    # Observe a completed durable checkpoint before injecting a process crash.
    Wait-Until {
        if (!(Test-Path $ledger)){return $false}
        $d=[IO.File]::ReadAllText($ledger)|ConvertFrom-Json
        $d.queues.PSObject.Properties[$ids.pending].Value.state -eq 'awaiting_confirmation'
    } 'pending queue in explicit ledger'
    $before=Ledger-Queues ([IO.File]::ReadAllText($ledger)|ConvertFrom-Json) $ids
    if ($before.denied.state -ne 'cancelled' -or $before.approved.state -ne 'completed' -or !$before.approved.approved -or $before.pending.approved){throw 'incorrect pre-crash states'}
    $old=$hub
    if (!$owned.Contains($old) -or $old.HasExited -or $old.StartInfo.FileName -ne (Resolve-Path "$Release/Hub/intelligent-hub.exe").Path -or !$old.StartInfo.Arguments.Contains($ledgerArg)){throw 'not the owned ledger Hub'}
    $old.Kill()
    if (!$old.WaitForExit(6000)){throw 'owned Hub did not exit'}
    $checkpoint=(Get-FileHash -LiteralPath $ledger).Hash
    try {$null=Receive-Control $waiting.call;throw 'pending action unexpectedly completed'}
    catch {if($_.Exception.Message -notin 'control: confirmation_unavailable','control: outcome_unknown'){throw};$interrupted=$_.Exception.Message}
    $oa=$manifest.origin_addr;$ca=([uri]$pair.core_url).Authority;$da=([uri]$dashboard).Authority
    foreach($addr in $oa,$ca,$da){if($addr -notmatch '^127\.0\.0\.1:\d+$'){throw 'unexpected rebind address'}}
    $script:hub=Launch "$Release/Hub/intelligent-hub.exe" "-desktop=false -origin-addr $oa -core-addr $ca -consent-addr $da $ledgerArg -no-runtime-file -stdin-control -print-ports-json -origin-token $ot -core-tokens $ct=fixture-core -consent-token $pt"
    $ready=$hub.StandardOutput.ReadLineAsync()
    if (!$ready.Wait(6000) -or !$ready.Result){throw 'replacement Hub not ready'}
    $m=$ready.Result|ConvertFrom-Json
    if ($m.origin_addr -ne $oa -or $m.core_url -ne $manifest.core_url -or $m.dashboard_url -ne $manifest.dashboard_url -or $hub.Id -eq $old.Id){throw 'replacement Hub identity mismatch'}
    $page=(Invoke-WebRequest "$dashboard/" -UseBasicParsing -Headers $dashboardAuth -TimeoutSec 3).Content
    if ($page -notmatch 'const CSRF = "([a-f0-9]{32})"'){throw 'no fresh trusted player'}
    $headers=@{'X-G2A-CSRF'=$Matches[1]}
    $status=Invoke-RestMethod "$dashboard/trusted/status" -Headers $headers -TimeoutSec 3
    $previous=@($status.sessions|Where-Object session_id -eq $sid)
    if ($previous.Count -ne 1){throw 'old session missing from replacement Hub'}
    $loaded=Ledger-Queues ([IO.File]::ReadAllText($ledger)|ConvertFrom-Json) $ids
    $recoveredPrompts=@(Pending queue_prompts|Where-Object {$_}).Count
    $health=Resident-Health
    $observe='returned'
    try {$null=Receive-Control (Send-Control @{op='observe'})} catch {$observe=$_.Exception.Message}
    $memory='returned'
    try {$null=Receive-Control (Send-Control @{op='memory'})} catch {$memory=$_.Exception.Message}
    # Do not send any write/confirm if grace permits a local read. The trusted
    # player explicitly retires the old grant before opening a new one.
    Decide 'revoke-session' @{session_id=$sid}
    $null=Resident-Health
    $grant3=Open-TestSession
    $fresh=View-TestFrame
    $mem=Receive-Control (Send-Control @{op='memory'})
    if (!$grant3 -or $grant3 -in $grant1,$grant2 -or (Recovery-ActiveSession) -eq $sid -or
        $fresh.epoch -ne $after.epoch -or $fresh.turn -ne $after.turn -or $fresh.rev -ne $after.rev -or
        $fresh.chat_delivered -or $mem.style -ne 'quiet' -or $null -ne $mem.milestone){throw 'regrant or memory mismatch'}
    $dbAfter=Ledger-DbFacts
    $exit=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game stop failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $effects=@($lines -match '^TRIAL_EFFECT ').Count;$messages=@($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count
    $pass=$previous[0].state -ne 'active' -and $observe -in 'control: permission_denied','control: revoked','control: not_connected' -and
        $memory -in 'control: permission_denied','control: revoked','control: not_connected' -and $effects -eq 1 -and $messages -eq 1 -and
        $loaded.denied.state -eq 'cancelled' -and $loaded.approved.state -eq 'completed' -and !$loaded.pending.approved -and
        $loaded.pending.state -in 'awaiting_confirmation','cancelled','aborted' -and $lines -notcontains 'TRIAL_CHAT_WRONG_AUDIENCE'
    [ordered]@{source='Field Trials; abrupt process termination, not power loss';verdict=$(if($pass){'pass'}else{'mismatch'});
        ledger_path=$ledger;ledger_sha256_after_kill=$checkpoint;db_path=[IO.Path]::GetFullPath("$work/memory.sqlite");exe_sha256=$sha;
        hub_sha256=(Get-FileHash $old.StartInfo.FileName).Hash;hub_pids=@($old.Id,$hub.Id);old_hub_exit=$old.ExitCode;agent_pid=$agent.Id;game_pid=$origin.Id;
        queues_before=$before;queues_reloaded=$loaded;replacement_pending_prompts=$recoveredPrompts;old_session_loaded=$previous[0].state;
        interrupted_reply=$interrupted;old_health=$health;old_observe=$observe;old_memory=$memory;regrant=$grant3;
        public_epoch=$fresh.epoch;turns=@($after.turn,$fresh.turn);revs=@($after.rev,$fresh.rev);db_before=$dbBefore;db_after=$dbAfter;no_db_before_consent=$true;
        approved_memory=$mem.style;game_effects=$effects;player_only_messages=$messages;agent_exit=$exit;game_exit=$origin.ExitCode}
}
