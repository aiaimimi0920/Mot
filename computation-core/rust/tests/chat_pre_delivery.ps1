# Fault in the private build only, after the real Hub accepted this ID and
# checked the grant, but before the first byte of an Origin request is sent.
function Add-PreDeliveryOverlay($replace){
    $src=(Resolve-Path "$root/intelligent-hub/internal/hub/engine.go").Path
    $code=[IO.File]::ReadAllText($src)
    $anchor='_, gErr = e.originClient.Execute(disp.url, disp.req)'
    if ([regex]::Matches($code,[regex]::Escape($anchor)).Count -ne 1){throw 'unexpected chat dispatch anchor'}
    $fault=@'
        if _, err := os.Stat("arm-before-origin"); err == nil {
            if disp.req.Kind != "deliver_chat" || msg.Audience != "player_only" || msg.Provenance != "ai_companion" { panic("unexpected dispatch") }
            if err := os.Rename("arm-before-origin","used-before-origin"); err != nil { panic(err) }
            if err := os.WriteFile("before-origin-id", []byte(msg.MessageID), 0600); err != nil { panic(err) }
            panic(http.ErrAbortHandler)
        } else if !os.IsNotExist(err) { panic(err) }
'@
    $dst="$work/pre-delivery-engine.go"
    [IO.File]::WriteAllText($dst,$code.Replace('"net/http"',"`"net/http`"`n`"os`"").Replace($anchor,"$fault`n$anchor"),$utf8)
    $replace[$src]=$dst
}
function Test-ChatPreDelivery {
    Start-TestAgent
    $g=Open-TestSession;$sid=Recovery-ActiveSession
    $first=View-TestFrame
    if (!$g -or !$sid -or $first.turn -ne 0 -or $first.chat_delivered){throw 'unexpected initial frame'}
    $null=Receive-Control (Send-Control @{op='presence';value='timely'})
    [IO.File]::WriteAllText("$work/arm-before-origin",'',$utf8)
    $mid=Next-PlayerFrame $first
    $dropped=[IO.File]::ReadAllText("$work/before-origin-id")
    if ($dropped -cnotmatch '^[0-9a-f]{32}$' -or $mid.companion.reason -ne 'public_turn_advanced' -or
        $mid.chat_delivered -ne $false -or $mid.chat_error -ne 'outcome_unknown'){throw 'missing unconfirmed progress event'}
    $same=View-TestFrame
    if ($same.rev -ne $mid.rev -or $same.delta -ne 'unchanged' -or $same.companion -or $same.chat_delivered){throw 'retried unchanged progress'}
    Decide 'revoke-session' @{session_id=$sid}
    $h=Resident-Health
    if ($h.authorized -ne $false){throw 'grant still active'}
    Expect-ControlError @{op='observe'} 'not_connected'
    Wait-Until {$n=Resident-Health; !$n.authorized -and $n.last_tick -eq 'idle' -and $n.tick_count -gt $h.tick_count} 'revoked idle observation'
    $new=Open-TestSession
    $ns=Recovery-ActiveSession
    if (!$new -or $g -eq $new -or !$ns -or $sid -eq $ns){throw 'not a fresh grant'}
    $null=Receive-Control (Send-Control @{op='presence';value='timely'})
    $baseline=View-TestFrame
    $ids=[IO.File]::ReadAllLines("$work/send-ids.txt")
    if ($ids.Count -ne 1 -or $ids[0] -cne $dropped -or $baseline.epoch -ne $mid.epoch -or $baseline.rev -ne $mid.rev -or
        $baseline.companion -or $baseline.chat_delivered){throw 'unexpected resend before new event'}
    $end=Next-PlayerFrame $baseline
    $repeat=View-TestFrame
    if ($end.epoch -ne $mid.epoch -or $end.rev -le $mid.rev -or $end.turn -ne 2 -or $end.status -ne 'Lost' -or
        $end.companion.reason -ne 'public_loss' -or !$end.chat_delivered -or $end.chat_error -or $repeat.delta -ne 'unchanged' -or
        $repeat.chat_delivered -or $repeat.companion){throw 'new event not delivered exactly once in this run'}
    $exit=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game stop failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log");$ids=[IO.File]::ReadAllLines("$work/send-ids.txt")
    if ($ids.Count -ne 2 -or $ids[0] -cne $dropped -or $ids[1] -ceq $dropped -or
        @($lines -match '^HINT_LABEL ').Count -ne 1 -or @($lines -match '^LOSS_LABEL lost 2 ').Count -ne 1 -or
        @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1 -or @($lines -match '^HINT_PLAYER_STEP ').Count -ne 2 -or
        @($lines -match '^TRIAL_(EFFECT|CHAT_WRONG_AUDIENCE)').Count -or (Test-Path "$work/queue-seen")){throw 'game / Hub evidence mismatch'}
    [ordered]@{exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;fixture='authorized chat cut before Origin dispatch';
        epoch=$end.epoch;revs=@($mid.rev,$same.rev,$baseline.rev,$end.rev);dropped_id=$dropped;client_error=$mid.chat_error;dropped_reason=$mid.companion.reason;
        visible_progress=0;sends_through_regrant=1;revoked_observe='not_connected';revoked_idle_tick=$true;fresh_grants=2;
        recovered_id=$ids[1];new_reason=$end.companion.reason;game_loss_labels=1;manual_clicks=2;remote_moves=0;agent_exit=$exit;game_exit=$origin.ExitCode}
}
