# Two local synthetic profiles (separate DB paths), same game rules and Hub.
# No player identity is fabricated in a grant. Reopen requires fresh approval.
function Test-ProfilePair {
    $spec=[IO.File]::ReadAllText("$PSScriptRoot/teammate-public.json",$utf8)|ConvertFrom-Json
    $profileExe="$work/mot-companiond.exe"
    [IO.File]::Copy("$crate/target/teammate/mot-companiond.exe",$profileExe,$false)
    if ((Get-FileHash $profileExe).Hash -ne '493B193371D443D65F3DB0A5E02AAC51D3EEF25CC1F11F6912A1C802C3ADD13A'){throw 'unexpected source candidate'}
    $proc=$origin;$log='game';$rounds=@();$grants=@();$lastEpoch=0
    foreach ($i in 0..3){
        $profileName=@('A','B','B','A')[$i]
        $timely=$profileName -eq 'A'
        if ($i -gt 0){
            foreach ($name in @('stop.fixture','registration.ready','teammate-finished') + @(0..3|ForEach-Object {"player-step-$_"})){
                if (Test-Path -LiteralPath "$game/$name"){[IO.File]::Move("$game/$name","$work/$i-$name")}
            }
            $log="round-$i"
            $proc=Launch $Godot "--headless --path `"$game`" --log-file `"$work/$log.log`" -- --hub --trial=09-09" $originEnv $log
            Wait-Until {if ($proc.HasExited){throw 'game exited before new epoch'};Test-Path "$game/registration.ready"} 'new profile game'
        }
        Start-TestAgent
        if ($agent.StartInfo.EnvironmentVariables.ContainsKey('MOT_RANKER_ADDR')){throw 'model adapter must be absent'}
        Expect-ControlError @{op='memory'} 'not_connected'
        Expect-ControlError @{op='ask_next'} 'not_connected'
        $grant=Open-TestSession
        if (!$grant -or $grants -contains $grant){throw 'fresh explicit grant missing'}
        $grants+=$grant
        $v=View-TestFrame
        if ($v.turn -ne 0 -or $v.epoch -le $lastEpoch){throw 'not a fresh round'}
        $lastEpoch=$v.epoch
        $row=[ordered]@{profile=$profileName;epoch=$v.epoch;agent_pid=$agent.Id;game_pid=$proc.Id;fresh_grant=$true}
        if ($i -lt 2){
            $mode=if ($timely){'timely'}else{'on_request'}
            $r=Receive-Control (Send-Control @{op='presence';value=$mode;consent=$true})
            if (!$r.across_sessions -or $r.mode -ne $mode -or (Test-Path "$work/$profileName.sqlite") -ne $timely){throw 'preference save mismatch'}
            $row.saved_mode=$mode
            $null=Receive-Control (Send-Control @{op='close'})
        }else{
            # No setting or style command on reopen. Same independent fixed clicks.
            $hole=Next-PlayerFrame $v
            $ask=Receive-Control (Send-Control @{op='ask_next'})
            if ($ask.choice -cne $spec.choice -or !$ask.why.Contains($spec.fact) -or !$ask.reply -or $ask.PSObject.Properties.Name -contains 'ticket'){throw 'missing public repair answer'}
            Start-Sleep -Seconds 13 # leave the welcome cooldown on both paths
            $fixed=Next-PlayerFrame $hole
            $third=Next-PlayerFrame $fixed
            Start-Sleep -Seconds 13
            $same=View-TestFrame
            if ($same.rev -ne $third.rev -or $same.delta -ne 'unchanged' -or $same.chat_delivered){throw 'idle repeat'}
            $sid=Recovery-ActiveSession
            if (!$sid){throw 'expected active fixture session'}
            Decide 'revoke-session' @{session_id=$sid}
            if ((Resident-Health).authorized -ne $false){throw 'withdrawal failed'}
            Expect-ControlError @{op='memory'} 'not_connected'
            Expect-ControlError @{op='ask_next'} 'not_connected'
            [IO.File]::WriteAllText("$game/player-step-3",'',$utf8)
            Wait-Until {Test-Path "$game/teammate-finished"} 'post-withdrawal click'
            Start-Sleep -Seconds 5
            if ((Resident-Health).authorized -ne $false -or (Pending queue_prompts)){throw 'unexpected authority'}
            $row.ask=$ask;$row.revoked_query_and_memory='not_connected'
        }
        $row.agent_exit=Stop-EpochCandidate
        [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
        if (!$proc.WaitForExit(10000) -or $proc.ExitCode -ne 0){throw 'game shutdown failed'}
        $row.game_exit=$proc.ExitCode
        $lines=[IO.File]::ReadAllLines("$work/$log.log")
        $labels=@($lines -match '^TEAM_LABEL ')
        $delivered=@($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count
        if ($delivered -ne $labels.Count -or @($lines -match '^TRIAL_(EFFECT|CHAT_WRONG_AUDIENCE)').Count){throw 'action, audience or delivery mismatch'}
        if ($i -lt 2){
            if ($delivered){throw 'unexpected setup speech'}
        }else{
            $row.frames=@($lines -match '^TEAM_PUBLIC ')
            if (($row.frames -join ';') -cne 'TEAM_PUBLIC 1 1 3;TEAM_PUBLIC 2 0 3;TEAM_PUBLIC 3 0 4;TEAM_PUBLIC 4 0 5'){throw 'manual trajectories differ'}
            $row.clicks=@($lines -match '^HINT_PLAYER_STEP ').Count
            $repairs=@($labels -cmatch '^TEAM_LABEL 2 b308de952be1f44e99e3e3b62c893431e287de11769d7e8583634068c0747954$')
            if ($row.clicks -ne 4 -or $repairs.Count -ne [int]$timely -or @($labels -match '^TEAM_LABEL 0 ').Count -ne [int]$timely -or $delivered -ne 2*[int]$timely){throw "unexpected game labels: $labels"}
            $row.repair_count=$repairs.Count;$row.repair_display=if ($timely){$spec.line}else{$null}
            $row.labels=$labels;$row.after_revoke_messages=0
        }
        $row.total_messages=$delivered;$row.remote_moves=0;$row.model_calls=0
        $rounds+=$row
    }
    if (($rounds[2].ask|ConvertTo-Json -Compress) -cne ($rounds[3].ask|ConvertTo-Json -Compress)){throw 'local answers differ'}
    [ordered]@{source='real headless Godot + paired Hub + Rust; local synthetic DB profiles, not separate Hub logins';
        exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;rounds=$rounds;model_endpoint_configured=$false}
}
