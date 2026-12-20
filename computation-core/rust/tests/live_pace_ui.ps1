# Same player-visible two-click loss, different explicitly selected local profiles.
function Set-PaceRound($n){
    if ($follow) { $originEnv.MOT_TEST_JOURNEY=$followCase }
    if ($env:MOT_TEST_PACE_PROFILE -cin 'journey-gate','journey-rail','journey-reset','journey-short','journey-blocked','journey-stall',
        'stage-winch','stage-winch-stall','stage-rework','stage-rework-stall',
        'pair-heat','pair-renamed','pair-swap','pair-target','pair-stall','pair-tight',
        'multi-free','multi-wide','multi-cool','multi-short','multi-wait','multi-four',
        'trigger-high','trigger-low','trigger-chain','trigger-reverse','trigger-gate','trigger-lock','trigger-drift','trigger-short',
        'bias-clean','bias-once','bias-steady','bias-cool','bias-shift','bias-stop','bias-switch','bias-wave',
        'risk-early','risk-now','risk-none','risk-room','risk-once','risk-reset',
        'adapt-clear','adapt-stay','adapt-known','adapt-equal','adapt-tight','adapt-gain') {
        $originEnv.MOT_TEST_JOURNEY=$env:MOT_TEST_PACE_PROFILE
    }
    if ($env:MOT_TEST_PACE_PROFILE -cin 'relearn-spike','relearn-shift','relearn-wave',
        'route-room','route-tight','route-proof','route-edge','route-cross',
        'review-tie','review-switch','review-stay','review-other','review-drift') {
        $originEnv.MOT_TEST_RELEARN=$env:MOT_TEST_PACE_PROFILE
    }
    if ($env:MOT_TEST_PACE_PROFILE -ceq 'goal-replan') { $originEnv.MOT_TEST_REPLAN='1' }
    if ($env:MOT_TEST_PACE_PROFILE -ceq 'effect-estimate') { $originEnv.MOT_TEST_ESTIMATE='1' }
    if ($env:MOT_TEST_PACE_PROFILE -ceq 'player-steps') { $originEnv.MOT_TEST_STEPS='1' }
    $originEnv.MOT_TEST_ROUND="$n"
    $originEnv.MOT_FIELD_PANEL_PORT_FILE="$work/pace-$n.port"
    $originEnv.MOT_FIELD_PANEL_TOKEN=[guid]::NewGuid().ToString('N')
}
function Test-PaceUI {
    $t=[IO.File]::ReadAllText("$PSScriptRoot/pace_text.json",$utf8)|ConvertFrom-Json
    function Press-Pace($k){
        [IO.File]::WriteAllText("$game/pace-click-$i-$script:click",$k,$utf8);$script:click++
    }
    function Read-Pace($field,$prefix){
        $watch=[Diagnostics.Stopwatch]::StartNew()
        do {
            $path="$game/pace-$i-$script:notice.json"
            if(Test-Path -LiteralPath $path){
                try{$v=[IO.File]::ReadAllText($path,$utf8)|ConvertFrom-Json}catch{$v=$null}
                if($v){$script:notice++;if($v.$field.StartsWith($prefix)){return $v}}
            }
            Start-Sleep -Milliseconds 60
        }while($watch.Elapsed.TotalSeconds -lt 18)
        throw "missing UI state: round=$i field=$field expected=$prefix"
    }
    if ($follow) {
        . "$PSScriptRoot/live_follow.ps1"
        return
    }
    if ($originEnv.MOT_TEST_JOURNEY) {
        . "$PSScriptRoot/live_journey.ps1"
        return
    }
    if ($originEnv.MOT_TEST_RELEARN) {
        . "$PSScriptRoot/live_relearn.ps1"
        return
    }
    if ($env:MOT_TEST_PACE_PROFILE -cin 'goal-replan','effect-estimate') {
        . "$PSScriptRoot/live_goal_replan.ps1"
        return
    }
    if ($env:MOT_TEST_PACE_PROFILE -ceq 'player-steps') {
        . "$PSScriptRoot/live_player_steps.ps1"
        return
    }
    $proc=$origin;$rows=@();$last=0;$grants=@()
    foreach($i in 0..4){
        $profileName=@('A','A','B','A','A')[$i]
        $script:notice=0;$script:click=0;$log='game'
        if($i){
            foreach($n in 'stop.fixture','registration.ready','player-step-0','player-step-1'){
                if(Test-Path "$game/$n"){[IO.File]::Move("$game/$n","$work/$i-$n")}
            }
            Set-PaceRound $i
            $log="pace-game-$i"
            $proc=Launch $Godot "--headless --path `"$game`" --log-file `"$work/$log.log`" -- --hub" $originEnv $log
            Wait-Until {if($proc.HasExited){throw 'game exited'};Test-Path "$game/registration.ready"} 'new game registration'
        }
        Start-TestAgent
        if($TenRounds -and $i -eq 4){
            # Fixture-owned stale endpoint accepts this probe once and closes it.
            $stub=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
            $stub.Start()
            try{
                $accept=$stub.AcceptTcpClientAsync()
                [IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$($stub.LocalEndpoint.Port)",$utf8)
                if(!$accept.Wait(7000)){throw 'no panel status probe'}
                $accept.Result.Dispose()
                $disconnected=(Read-Pace mode $t.revoked).mode
            }finally{$stub.Stop()}
        }
        $g=Open-TestSession
        if(!$g -or $g -in $grants){throw 'missing fresh player grant'}
        $grants+=$g
        & {$token=$originEnv.MOT_FIELD_PANEL_TOKEN;Expect-ControlError @{op='memory'} 'unauthenticated'}
        $v=View-TestFrame
        if($v.epoch -le $last -or $v.turn -ne 0 -or $v.chat_delivered){throw 'unexpected initial board or speech'}
        $last=$v.epoch
        [IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
        if($TenRounds -and $i -eq 4){Press-Pace Reconnect}
        $expected=if($i -eq 3){$t.key}else{$t.quiet}
        $ui=Read-Pace mode $expected
        $row=[ordered]@{profile=$profileName;epoch=$v.epoch;opening_label=$ui.mode;agent_pid=$agent.Id;game_pid=$proc.Id}
        if($TenRounds){
            $row.agent_working_set_bytes=$agent.WorkingSet64
            if($i -eq 4){$row.before_fresh_grant=$disconnected}
            Press-Pace Saved
            $saved=if($i -eq 3){$t.savedKey}else{$t.none}
            $row.persisted_at_entry=(Read-Pace reply $saved).reply
        }
        if($i -le 1){
            Press-Pace Less
            $once=Read-Pace reply $t.once
            if($once.mode -cne $t.key){throw 'wrong session mode'}
            if($i -eq 0){
                Press-Pace No
                $row.decision=(Read-Pace reply $t.no).reply
                if(Test-Path "$work/A.sqlite*"){throw 'declined preference saved'}
            }else{
                Press-Pace Save
                $row.decision=(Read-Pace reply $t.saved).reply
                if(!(Test-Path "$work/A.sqlite")){throw 'explicit preference not saved'}
                if($TenRounds){
                    Press-Pace QuietOnce
                    $q=Read-Pace reply $t.onceQuiet
                    if($q.mode -cne $t.quiet){throw 'session mute not applied'}
                    Press-Pace Saved
                    $row.while_muted=(Read-Pace reply $t.savedKey).reply
                    $mid=Next-PlayerFrame $v
                    $end=Next-PlayerFrame $mid
                    if($end.status -ne 'Lost' -or $end.chat_delivered){throw 'session mute disturbed player'}
                }
            }
        }else{
            if($TenRounds -and $i -eq 2){
                Press-Pace AskReorder
                $row.invalidated=(Read-Pace reply $t.changed).reply
            }
            Press-Pace Ask
            $row.asked=(Read-Pace reply $t.ask).reply
            if(!$row.asked.Contains($t.choice)){throw 'answer missing the public choice'}
            $mid=Next-PlayerFrame $v
            $end=Next-PlayerFrame $mid
            if($mid.turn -ne 1 -or $mid.chat_delivered -or $end.status -ne 'Lost' -or $end.turn -ne 2){throw 'expected ordinary turn then loss'}
            if($i -eq 3){
                Start-Sleep -Seconds 13
                $same=View-TestFrame
                if($same.rev -ne $end.rev -or $same.chat_delivered){throw 'repeated terminal speech'}
                Press-Pace Quiet
                $row.cleared=(Read-Pace reply $t.clear).reply
            }
            if($i -eq 4){
                Decide 'revoke-session' @{session_id=(Recovery-ActiveSession)}
                $row.revoked=(Read-Pace mode $t.revoked).mode
            }
        }
        if(Pending queue_prompts){throw 'unexpected action'}
        $row.agent_exit=Stop-EpochCandidate
        [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
        if(!$proc.WaitForExit(10000) -or $proc.ExitCode){throw 'game exit failed'}
        $lines=[IO.File]::ReadAllLines("$work/$log.log")
        if($TenRounds -and $i -ge 2){
            $row.ask_ms=@($lines -match '^PACE_ASK_MS [0-9]+$'|ForEach-Object {[int]($_.Split(' ')[1])})
            $n=if($i -eq 2){2}else{1}
            if(@($lines -eq 'PACE_BUSY').Count -ne $n -or $row.ask_ms.Count -ne $n -or @($row.ask_ms|Where-Object {$_ -gt 5000}).Count){throw 'ask time or busy state mismatch'}
        }
        $chat=@($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count
        $loss=@($lines -ceq "PACE_LOSS_LABEL $($t.loss)").Count
        if($chat -ne [int]($i -eq 3) -or $loss -ne $chat -or @($lines -match '^TRIAL_(CHAT_WRONG_AUDIENCE|EFFECT)').Count){throw "unexpected game deliveries: $chat/$loss"}
        if($profileName -eq 'B' -and (Test-Path "$work/B.sqlite*")){throw 'B inherited storage'}
        $row.player_only_messages=$chat;$row.game_exit=$proc.ExitCode;$row.remote_moves=0
        if($loss){$row.game_chat=$t.loss}
        $rows+=$row
    }
    [ordered]@{source='real Field Trials Godot buttons and labels, local Hub and Rust; isolated synthetic DB profiles (not account logins)';exe_sha256=$agentSha;
        hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;model_endpoint_configured=$false;rounds=$rows}
}
