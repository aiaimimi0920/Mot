function Recovery-ActiveSession {
    $snapshot=Invoke-RestMethod "$dashboard/trusted/status" -Headers $headers -TimeoutSec 3
    $sessions=@($snapshot.sessions|Where-Object {$_.slot_id -eq $slot -and $_.state -eq 'active'})
    if ($sessions.Count -gt 1){throw 'multiple active fixture sessions'}
    if ($sessions.Count -eq 1){$sessions[0].session_id}
}

# Only test-owned processes, independent synthetic player approvals, same board.
function Test-RestartObservation {
    if (!$firstSession -or (Recovery-ActiveSession)){throw 'old grant not closed'}
    $oldPort=$port
    $probe=[Net.Sockets.TcpClient]::new()
    try {$probe.Connect('127.0.0.1',$oldPort);throw 'old endpoint still accepting connections'}
    catch [Net.Sockets.SocketException]{if ($_.Exception.SocketErrorCode -ne 'ConnectionRefused'){throw}}
    finally {$probe.Dispose()}

    $ids=@($prompt.prompt_id)
    $exits=@($proc.ExitCode)
    foreach ($approve in @($false,$true)){
        $new=Launch "$dir/mot-companiond.exe" 'start' $settings '' $dir
        $ready=$new.StandardOutput.ReadLineAsync()
        Wait-Until {if ($ready.IsCompleted -or $new.HasExited){throw 'candidate did not wait for fresh approval'};Pending scope_prompts} 'fresh restart authorization'
        $p=@(Pending scope_prompts)[0]
        if (!$p.prompt_id -or $ids -contains $p.prompt_id -or (Recovery-ActiveSession)){throw 'unexpected reused approval'}
        $ids+=$p.prompt_id
        Decide 'decide-scope' @{prompt_id=$p.prompt_id;approved=$approve;remember_auto_join=$false}
        if (!$ready.Wait(6000)){throw 'no restart outcome'}
        if (!$approve){
            if (!$new.WaitForExit(6000) -or $new.ExitCode -eq 0 -or $ready.Result -or (Recovery-ActiveSession)){throw 'declined restart did not fail closed'}
            $exits+=$new.ExitCode
            continue
        }
        if ($ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw 'no approved listener'}
        $port=[int]$Matches[1]
        $clientEnv=@{MOT_COMPANION_TOKEN=$token;MOT_LISTEN="127.0.0.1:$port"}
        $sid=Recovery-ActiveSession
        $state=Candidate-Client status
        if (!$sid -or $sid -eq $firstSession -or !$state.connected -or $state.mode -ne 'read_only' -or $state.memory -ne 'off' -or $state.pending_queue){throw 'unexpected recovery mode'}
        $v=Candidate-Client observe
        if ($v.epoch -ne $after.epoch -or $v.rev -ne $after.rev -or $v.turn -ne $before.turn -or $v.status -ne $before.status -or $v.suggestion -or $v.chat_delivered){throw 'public frame changed across restart'}
        Expect-ControlError @{op='confirm';ticket='never-issued'} 'read_only'
        Expect-ControlError @{op='remember';key='style';value='quiet';consent=$true} 'read_only'
        if (Pending queue_prompts){throw 'unexpected post-restart queue'}
        $stopped=Candidate-Client stop
        if (!$stopped.stopped -or !$new.WaitForExit(6000) -or $new.ExitCode -ne 0 -or (Recovery-ActiveSession) -or $hub.HasExited -or $origin.HasExited){throw 'restart cleanup failed'}
        $exits+=$new.ExitCode
    }
    [ordered]@{hub_pid=$hub.Id;game_pid=$origin.Id;partial_frame_disconnected=$true;before_turn=$before.turn;reconnect_session=$firstSession;control_reused_grant=$true;old_endpoint='ConnectionRefused';restart_reused_grant=$false;reauthorized_session=$sid;scope_prompts=$ids;candidate_exits=$exits;restart_epoch=$v.epoch;restart_rev=$v.rev;restart_turn=$v.turn;restart_status=$v.status}
}
