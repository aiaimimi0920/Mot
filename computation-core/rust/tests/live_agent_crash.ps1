# The Windows paired Hub normally waits for an OS signal. Keep exactly its
# normal shutdown path, but select a private stdin stop for this fixture only.
. "$PSScriptRoot/chat_ack_fixture.ps1"
function New-StoppableFixtureHub {
    $src=(Resolve-Path "$root/intelligent-hub/cmd/intelligent-hub/main.go").Path
    $text=[IO.File]::ReadAllText($src)
    if ([regex]::Matches($text,'<-sigCh').Count -ne 1){throw 'unexpected paired Hub entry point'}
    $overlay="$work/hub-entry.go"
    [IO.File]::WriteAllText($overlay,$text.Replace('<-sigCh','var ignored string; for { if _, err := fmt.Fscan(os.Stdin, &ignored); err != nil { break } }'),$utf8)
    $replace=@{};$replace[$src]=$overlay
    if ($ChatAckLoss -or $ChatPreDelivery){Add-ChatAckOverlay $replace}
    [IO.File]::WriteAllText("$work/overlay.json",(@{Replace=$replace}|ConvertTo-Json),$utf8)
    Push-Location "$root/intelligent-hub"
    $proxy=$env:GOPROXY;$tc=$env:GOTOOLCHAIN
    try {
        $env:GOPROXY='off';$env:GOTOOLCHAIN='local'
        go build -mod=readonly "-overlay=$work/overlay.json" -o "$work/fixture-hub.exe" ./cmd/intelligent-hub
        if ($LASTEXITCODE){throw 'offline fixture Hub build failed'}
    }finally{$env:GOPROXY=$proxy;$env:GOTOOLCHAIN=$tc;Pop-Location}
    "$work/fixture-hub.exe"
}
function Test-AgentCrash {
    Start-TestAgent
    $victim=$agent;$victimId=$agent.Id
    $g=Open-TestSession;$sid=Recovery-ActiveSession
    if (!$g -or !$sid){throw 'missing first explicit grant'}
    $first=View-TestFrame
    Set-PlayerPresence timely
    $saved=Receive-Control (Send-Control @{op='remember';key='style';value='warm';consent=$true})
    if (!$saved.saved){throw 'style not acknowledged'}
    $mid=Next-PlayerFrame $first
    if ($ChatAckLoss){[IO.File]::WriteAllText("$work/arm-chat-drop",'',$utf8)}
    $end=Next-PlayerFrame $mid
    if ($end.status -ne 'Lost' -or $end.turn -ne 2 -or $end.companion.reason -ne 'public_loss'){throw 'missing first loss event'}
    if ($ChatAckLoss){
        if ($end.chat_delivered -ne $false -or $end.chat_error -ne 'outcome_unknown'){throw 'ambiguous chat incorrectly reported'}
        $atLoss=[IO.File]::ReadAllLines("$work/send-ids.txt")
        $unacked=[IO.File]::ReadAllText("$work/unacked-id.txt")
        if ($unacked -cnotmatch '^[0-9a-f]{32}$' -or $atLoss[-1] -cne $unacked -or @($atLoss|Select-Object -Unique).Count -ne $atLoss.Count){throw 'unexpected send IDs'}
        $again=View-TestFrame
        if ($again.delta -ne 'unchanged' -or $again.rev -ne $end.rev -or $again.companion -or $again.chat_delivered){throw 'same-process replay after uncertain delivery'}
    }elseif (!$end.chat_delivered){throw 'missing first loss delivery'}
    $card=(Receive-Control (Send-Control @{op='review_learning'})).proposal
    if (!$card.ticket){throw 'missing pending round-local review'}
    $expected=(Resolve-Path "$crate/target/catalog/mot-companiond.exe").Path
    if (!$owned.Contains($victim) -or $victim.HasExited -or $victim.Id -ne $victimId -or
        $victim.MainModule.FileName -ne $expected -or $victim.StartInfo.WorkingDirectory -ne $work){throw 'not our catalog child'}
    $victim.Kill()
    if (!$victim.WaitForExit(6000) -or $victim.ExitCode -eq 0){throw 'unexpected crash exit'}
    Decide 'revoke-session' @{session_id=$sid}
    Start-TestAgent
    if ($agent.Id -eq $victimId -or (Resident-Health).authorized -ne $false -or (Recovery-ActiveSession)){throw 'unexpected grant recovery'}
    Expect-ControlError @{op='ask_next'} 'not_connected'
    Expect-ControlError @{op='memory'} 'not_connected'
    if ($ChatAckLoss){
        $idle=Resident-Health
        Wait-Until {$h=Resident-Health;$h.last_tick -eq 'idle' -and $h.tick_count -gt $idle.tick_count -and !$h.authorized} 'revoked resident tick'
    }
    $new=Open-TestSession
    if (!$new -or $new -eq $g -or (Recovery-ActiveSession) -eq $sid){throw 'not a new grant'}
    $mem=Receive-Control (Send-Control @{op='memory'})
    $fresh=View-TestFrame
    $pending=(Receive-Control (Send-Control @{op='review_learning'})).proposal
    $repeat=View-TestFrame
    if ($mem.style -ne 'warm' -or $mem.milestone -or $pending -or $fresh.delta -ne 'first_frame' -or
        $fresh.status -ne 'Lost' -or $fresh.epoch -ne $end.epoch -or $fresh.rev -ne $end.rev -or
        $fresh.turn -ne $end.turn -or $repeat.delta -ne 'unchanged' -or $repeat.rev -ne $end.rev -or (Pending queue_prompts)){throw 'unexpected recovered state'}
    $normal=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game stop failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $labels=@($lines -cmatch '^LOSS_LABEL lost 2 [0-9a-f]{64}$').Count
    $shown=@($lines -match '^HINT_LABEL ').Count
    $before=@($first,$mid,$end|Where-Object {$_.chat_delivered}).Count
    if (!$labels -or @($lines -match '^TRIAL_(EFFECT|CHAT_WRONG_AUDIENCE)').Count){throw 'game-side effect mismatch'}
    $receipt=[ordered]@{exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;hub_mode='paired source, stdin shutdown overlay only';
        agent_pids=@($victimId,$agent.Id);agent_exits=@($victim.ExitCode,$normal);game_exit=$origin.ExitCode;epoch=$end.epoch;revs=@($end.rev,$fresh.rev,$repeat.rev);
        fresh_grants=2;ungranted_ask_and_memory='not_connected';saved_style=$mem.style;pending_review_after_restart=$false;game_loss_labels=$labels;
        visible_labels=$shown;delivered_before_crash=$before;rejoin_chat=$fresh.chat_delivered;
        replayed=[bool]($fresh.companion -or $fresh.chat_delivered -or $repeat.companion -or $repeat.chat_delivered -or $labels -ne 1 -or $shown -ne $before);remote_moves=0}
    if ($ChatAckLoss){
        $ids=[IO.File]::ReadAllLines("$work/send-ids.txt")
        $receipt.hub_mode='paired source, stdin shutdown + one post-dispatch chat reply dropped'
        $receipt.chat_ack=@{message_id=$unacked;send_ids=$ids;client_error=$end.chat_error;confirmed_before_crash=$before;sends_at_fault=$atLoss.Count;
            same_id_fixture_duplicates=1;revoked_idle_tick=$true;queue_submit_seen=(Test-Path "$work/queue-seen")}
        $receipt.replayed=[bool]($fresh.companion -or $fresh.chat_delivered -or $repeat.companion -or $repeat.chat_delivered -or
            $labels -ne 1 -or $shown -ne ($before+1) -or $ids.Count -ne $atLoss.Count -or $ids.Count -ne $shown -or $receipt.chat_ack.queue_submit_seen)
    }
    $receipt
}
