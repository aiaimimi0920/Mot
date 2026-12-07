# Exercise the copied user entry points, including the shipped status/stop client.
function Candidate-Client($op){
    $shell=(Get-Process -Id $PID).Path
    $p=Launch $shell "-NoProfile -NonInteractive -Command `"& '.\control.ps1' $op | ConvertTo-Json -Compress`"" $clientEnv '' $dir
    $line=$p.StandardOutput.ReadToEndAsync()
    if (!$p.WaitForExit(38000) -or $p.ExitCode -ne 0){throw "candidate client failed: $op"}
    $line.GetAwaiter().GetResult()|ConvertFrom-Json
}
function Test-LocalCandidate {
    $dir="$work/candidate"
    if ($ControlRecovery){
        $frozen="$crate/target/local-candidate"
        if ((Get-FileHash -LiteralPath "$frozen/mot-companiond.exe").Hash -ne '2D0A5372704E91193A00D4B820ED5514AF7CE2D8B9712D0DCBE2E40D61D4F7F6'){throw 'not the delivered candidate'}
        $null=New-Item -ItemType Directory $dir
        foreach ($name in 'mot-companiond.exe','control.ps1','LOCAL.md'){Copy-Item -LiteralPath "$frozen/$name" -Destination $dir}
    }else{& "$crate/pack-local.ps1" -Destination $dir}
    $files=@(Get-ChildItem -LiteralPath $dir -Force|Sort-Object Name|ForEach-Object Name)
    if (($files -join ',') -ne 'control.ps1,LOCAL.md,mot-companiond.exe'){throw 'unexpected candidate contents'}
    $token=[guid]::NewGuid().ToString('N')
    $settings=@{MOT_COMPANION_TOKEN=$token;MOT_LISTEN='127.0.0.1:0';MOT_SLOT=$slot;MOT_CORE_ADDR=([uri]$pair.core_url).Authority;MOT_CORE_TOKEN=$pair.core_token}
    if ($ControlRecovery){
        $store=(New-Item -ItemType Directory "$work/memory-probe").FullName
        $settings.MOT_MEMORY_DB="$store/companion.sqlite"
    }
    $proc=Launch "$dir/mot-companiond.exe" 'start' $settings '' $dir
    $ready=$proc.StandardOutput.ReadLineAsync()
    Wait-Until {if ($proc.HasExited){throw "candidate exited $($proc.ExitCode) before authorization"};Pending scope_prompts} 'candidate scope prompt'
    $prompt=@(Pending scope_prompts)[0]
    Decide 'decide-scope' @{prompt_id=$prompt.prompt_id;approved=$true;remember_auto_join=$false}
    if (!$ready.Wait(6000) -or $ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw 'no candidate READY'}
    $port=[int]$Matches[1]
    $clientEnv=@{MOT_COMPANION_TOKEN=$token;MOT_LISTEN="127.0.0.1:$port"}
    $status=Candidate-Client status
    if (!$status.connected -or $status.mode -ne 'read_only' -or $status.memory -ne 'off' -or $status.pending_queue){throw 'unsafe default mode'}
    $before=Candidate-Client observe
    if ($ControlRecovery){
        $firstSession=Recovery-ActiveSession
        # Drop the transport mid-frame. It is not a valid command, and is never retried.
        $broken=[Net.Sockets.TcpClient]::new('127.0.0.1',$port)
        try {$bytes=$utf8.GetBytes('{"op":"observe"');$broken.GetStream().Write($bytes,0,$bytes.Length)}
        finally {$broken.Dispose()}
    }
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    Start-Sleep -Milliseconds 5500
    $after=Candidate-Client observe
    if ($before.turn -ne 0 -or $after.turn -ne 0 -or $after.status -ne 'Playing' -or $after.epoch -ne $before.epoch -or $after.rev -le $before.rev -or $after.suggestion -or $after.chat_delivered){throw 'public observation or isolation mismatch'}
    Expect-ControlError @{op='confirm';ticket='never-issued'} 'read_only'
    Expect-ControlError @{op='remember';key='style';value='quiet';consent=$true} 'read_only'
    if (Pending queue_prompts){throw 'unexpected queue prompt'}
    if ($ControlRecovery){
        if ((Recovery-ActiveSession) -ne $firstSession -or (Pending scope_prompts)){throw 'control reconnect lost original grant'}
    }
    $stop=Candidate-Client stop
    if (!$stop.stopped -or !$proc.WaitForExit(6000) -or $proc.ExitCode -ne 0 -or $hub.HasExited -or $origin.HasExited){throw 'candidate did not exit independently'}
    if ($ControlRecovery){$recovery=Test-RestartObservation}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $world=@($lines|Where-Object {$_.StartsWith('G2A_SOKOBAN_WORLD: ')})
    if ($world.Count -ne 1 -or ($world[0].Substring('G2A_SOKOBAN_WORLD: '.Length)|ConvertFrom-Json).moves -ne 0 -or @($lines|Where-Object {$_ -match '^(G2A_SOKOBAN_MOVE:|TRIAL_CHAT_)'}).Count){throw 'game board changed or received chat'}
    if ((Get-ChildItem -LiteralPath $dir -Force).Count -ne 3){throw 'unexpected persisted file'}
    $record=[ordered]@{source='headless-live';files=$files;exe_sha256=(Get-FileHash "$dir/mot-companiond.exe").Hash;scope_prompt=$prompt.prompt_id;status=$status;epoch=$after.epoch;rev_before=$before.rev;rev_after=$after.rev;turn_after=$after.turn;game_world_snapshots=$world.Count;remote_effects=0;messages=0;candidate_exit=$proc.ExitCode;hub_and_game_survived_stop=$true}
    if ($ControlRecovery){
        if (@(Get-ChildItem -LiteralPath $store -Force).Count){throw 'unexpected memory persistence'}
        $record.recovery=$recovery;$record.memory_files=0;$record.fixture_game_exit=$origin.ExitCode
    }
    $record
}
