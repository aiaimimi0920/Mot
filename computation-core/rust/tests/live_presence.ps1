# Three clean game/agent processes, one synthetic Hub identity and isolated DB.
function Set-PlayerPresence($mode){
    # Invoke the shipped local control script, in a child with synthetic credentials only.
    $p=Launch (Get-Command powershell.exe).Source "-NoProfile -NonInteractive -File `"$crate/control.ps1`" presence -Value $mode -Consent" @{MOT_LISTEN="127.0.0.1:$port";MOT_COMPANION_TOKEN=$token}
    if (!$p.WaitForExit(8000) -or $p.ExitCode -ne 0){throw 'local preference control failed'}
}
function Test-Presence {
    $epochs=@();$chats=@();$grants=@();$exits=@();$losses=@();$labels=@()
    $proc=$origin
    $agentIds=@();$order=@{}
    foreach ($i in 1..3){
        $log=if ($i -eq 1){'game'}else{"presence-$i"}
        if ($i -gt 1){
            foreach ($marker in 'registration.ready','stop.fixture'){
                [IO.File]::Move("$game/$marker","$work/$i-$marker")
            }
            foreach ($step in 0,1){[IO.File]::Move("$game/player-step-$step","$work/$i-player-step-$step")}
            $proc=Launch $Godot "--headless --path `"$game`" --log-file `"$work/$log.log`" -- --hub" $originEnv $log
            Wait-Until {if ($proc.HasExited){throw 'game exited'};Test-Path "$game/registration.ready"} 'new game registration'
        }
        Start-TestAgent
        $agentIds+=$agent.Id
        if ($SessionOrder){Expect-ControlError @{op='ask_next'} 'not_connected'}
        $g=Open-TestSession
        if (!$g -or $grants -contains $g){throw 'fresh explicit grant missing'}
        $grants+=$g
        $view=View-TestFrame
        if (($epochs.Count -and $view.epoch -le $epochs[-1]) -or $view.turn -ne 0){throw 'not a new game'}
        $epochs+=$view.epoch
        if ($i -eq 1){
            if ($view.chat_delivered -or $view.companion){throw 'unexpected default speech'}
            Set-PlayerPresence on_request
            $ans=Receive-Control (Send-Control @{op='ask_next'})
            if (!$ans.choice -or !$ans.why -or (Test-Path "$work/memory.sqlite*")){throw 'request only failed'}
            if ($SessionOrder){
                $old=$view.suggestion.ticket
                if (!$old -or !(Receive-Control (Send-Control @{op='decline';ticket=$old})).declined){throw 'first decline not accepted'}
            }
        }elseif ($i -eq 2){
            if (!$view.chat_delivered -or $view.companion.reason -ne 'first_public_view'){throw 'approved preference not restored'}
            if ($SessionOrder){
                if ($view.delta -ne 'first_frame' -or !$view.suggestion.ticket -or $old -eq $view.suggestion.ticket){throw 'not a fresh suggestion'}
                foreach ($copy in 1..2){Expect-ControlError @{op='decline';ticket=$old} 'invalid_confirmation'}
                $stable=View-TestFrame
                if ($stable.epoch -ne $view.epoch -or $stable.rev -ne $view.rev -or $stable.delta -ne 'unchanged' -or
                    $stable.suggestion.ticket -ne $view.suggestion.ticket -or $stable.chat_delivered){throw 'late decline disturbed the fresh round'}
                $order=@{old_decline_accepted=$true;late_declines_rejected=2;fresh_ticket_unchanged=$true;new_round_rev=$stable.rev}
            }
        }else{
            if ($view.chat_delivered -or $view.companion){throw 'deleted preference revived'}
            $ask=Receive-Control (Send-Control @{op='ask_next'})
            if (!$ask.choice -or !$ask.why){throw 'silent rejoin did not answer'}
        }
        if ($i -le 2){
            $mid=Next-PlayerFrame $view
            $end=Next-PlayerFrame $mid
            if ($mid.status -ne 'Playing' -or $mid.chat_delivered -or $end.status -ne 'Lost' -or $end.turn -ne 2 -or $end.suggestion){throw 'expected public loss after two independent clicks'}
            if ($i -eq 1 -and ($end.companion -or $end.chat_delivered)){throw 'request-only loss was not silent'}
            # No player input; include automatic observations past the voice cooldown.
            if ($i -eq 2){Start-Sleep -Seconds 13}
            $same=View-TestFrame
            if ($same.rev -ne $end.rev -or $same.epoch -ne $end.epoch -or $same.delta -ne 'unchanged' -or $same.chat_delivered){throw 'repeated loss feedback'}
            $losses+=@{status=$end.status;turn=$end.turn;revs=@($view.rev,$mid.rev,$end.rev,$same.rev)}
        }
        if ($i -eq 1){Set-PlayerPresence timely}
        if ($i -eq 2){
            if (!(Receive-Control (Send-Control @{op='forget';key='presence'})).deleted){throw 'clear failed'}
            $sid=Recovery-ActiveSession
            if (!$sid){throw 'no session'}
            Decide 'revoke-session' @{session_id=$sid}
            if ((Resident-Health).authorized -ne $false){throw 'expected revoked session'}
            if ($SessionOrder){
                Expect-ControlError @{op='ask_next'} 'not_connected'
                if (Pending queue_prompts){throw 'unexpected action prompt'}
                $order.revoked_ask='not_connected'
            }
        }
        $exits+=Stop-EpochCandidate
        [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
        if (!$proc.WaitForExit(10000) -or $proc.ExitCode -ne 0){throw 'game shutdown failed'}
        $lines=[IO.File]::ReadAllLines("$work/$log.log")
        $count=@($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count
        $lossLabel=@($lines -cmatch '^LOSS_LABEL lost 2 [0-9a-f]{64}$')
        $steps=if ($i -le 2){2}else{0}
        if (@($lines -match '^HINT_PLAYER_STEP ').Count -ne $steps -or $lossLabel.Count -ne [int]($i -eq 2) -or
            @($lines -match '^HINT_LABEL ').Count -ne $count -or $count -ne (2*[int]($i -eq 2)) -or @($lines -match '^TRIAL_(CHAT_WRONG_AUDIENCE|EFFECT)').Count){throw 'unexpected visible label, player click, delivery or movement'}
        $labels+=$lossLabel
        $chats+=$count
    }
    if ($SessionOrder -and @($agentIds|Select-Object -Unique).Count -ne 3){throw 'expected three distinct agent processes'}
    [ordered]@{source='headless Field Trials + paired loopback Hub + synthetic player';exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;epochs=$epochs;fresh_grants=$grants.Count;player_only_messages=$chats;remote_moves=0;losses=$losses;visible_loss_labels=$labels;idle_after_loss_seconds=13;silent_rejoin_answered=$true;player_clicks=@(2,2,0);ask_only_without_db=$true;cleared_then_restarted=$true;revoked_authorized=$false;agent_exits=$exits;game_exits=@(0,0,0);agent_pids=$agentIds;session_order=$order}
}
