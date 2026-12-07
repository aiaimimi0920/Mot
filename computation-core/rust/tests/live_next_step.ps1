# Normal grant only: compare the local answer with the real public advice
# card; one independent player click advances the game, never a queue.
function Test-AskGesture($expected,$playerPort=$port) {
    $envAsk=@{MOT_LISTEN="127.0.0.1:$playerPort";MOT_COMPANION_TOKEN=$token}
    if ($PlayerKit){
        $cmd=@([IO.Directory]::GetFiles($binRoot,'*.cmd'))
        if ($cmd.Count -ne 1){throw 'missing player launcher'}
        $p=Launch $env:ComSpec ('/d /c "'+[IO.Path]::GetFileName($cmd[0])+'"') $envAsk '' $binRoot
    }else{$p=Launch "$binRoot/target/next-step/mot-ask.exe" '' $envAsk}
    $reader=[IO.StreamReader]::new($p.StandardOutput.BaseStream,$utf8)
    try {
        $out=$reader.ReadToEndAsync()
        $p.StandardInput.BaseStream.WriteByte(10)
        $p.StandardInput.BaseStream.Flush()
        if (!$p.WaitForExit(24000) -or $p.ExitCode -ne 0){throw 'player adapter did not finish normally'}
        $text=$out.GetAwaiter().GetResult()
        if (!$expected){
            $msg=[IO.File]::ReadAllText("$PSScriptRoot/player-offline.txt").Trim()
            if (($text.TrimEnd() -split '\r?\n')[-1] -cne $msg){throw 'missing player disconnect notice'}
        }else{foreach ($field in 'choice','why','reply'){
            if (!$expected.$field -or !$text.Contains($expected.$field)){throw "missing player-facing $field"}
        }}
        if ($text.Contains($token) -or $text.Contains('ask_next')){throw 'internal control data in player answer'}
    } finally {$reader.Dispose()}
}
function Test-NextStep {
    Start-TestAgent
    if (!(Open-TestSession) -or !(Resident-Health).authorized){throw 'explicit grant missing'}
    $first=View-TestFrame
    $q=@{op='ask_next'}
    $a=Receive-Control (Send-Control $q)
    Test-AskGesture $a
    if (!$first.chat_delivered -or $first.suggestion.reason -ne 'public_calibration' -or
        !$a.reply -or $a.choice -ne $first.suggestion.choice -or $a.why -ne $first.suggestion.explanation -or
        $a.PSObject.Properties.Name -contains 'ticket'){throw 'opening answer mismatch'}
    if (!(Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})).saved){throw 'quiet preference not saved'}
    $second=Next-PlayerFrame $first
    $b=Receive-Control (Send-Control $q)
    if ($second.suggestion.reason -ne 'public_reference' -or $b.choice -eq $a.choice -or
        $b.why -ne $second.suggestion.explanation -or $b.choice -ne $second.suggestion.choice -or
        !$b.reply -or $b.reply.Length -ge $a.reply.Length){throw 'second answer mismatch'}
    $idle=$null
    if ($PlayerKit){
        $gate=Launch (Get-Command node.exe).Source "`"$PSScriptRoot/loopback_gate.mjs`" $port"
        if ((Gate-Line) -notmatch '^READY (\d+)$'){throw 'player link unavailable'}
        $link=[int]$Matches[1]
        Test-AskGesture $b $link
        Switch-Gate down
        Test-AskGesture $null $link
        Switch-Gate up
        Test-AskGesture $b $link
        $gate.StandardInput.WriteLine('stop');$gate.StandardInput.Flush()
        if (!$gate.WaitForExit(6000) -or $gate.ExitCode -ne 0){throw 'player link did not stop'}
        $before=Resident-Health
        $timer=[Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds 180
        $after=Resident-Health
        $same=View-TestFrame
        if (!$after.authorized -or $after.last_tick -ne 'observed' -or $after.tick_count -lt $before.tick_count+30 -or
            $second.epoch -ne $same.epoch -or $second.rev -ne $same.rev -or $same.delta -ne 'unchanged' -or $same.chat_delivered){throw 'idle observation mismatch'}
        $idle=@{seconds=$timer.Elapsed.TotalSeconds;ticks=@($before.tick_count,$after.tick_count);revs=@($second.rev,$same.rev);player_link_down_notice=$true;explicit_query_after_link_up=$true}
    }else{Test-AskGesture $b}
    $exit=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    if (@($lines -match '^HINT_PLAYER_STEP ').Count -ne 1 -or @($lines -match '^TRIAL_EFFECT ').Count -or
        @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1 -or $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'unexpected chat or action'}
    [ordered]@{source='headless Field Trials + loopback Hub + Rust';trial='08-09';exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;
        public_revs=@($first.rev,$second.rev);local_queries=$(if ($PlayerKit){5}else{4});adapter_gestures=$(if ($PlayerKit){4}else{2});idle=$idle;adapter_sha256=(Get-FileHash "$binRoot/target/next-step/mot-ask.exe").Hash;warm=$a;quiet=$b;game_chats=1;remote_moves=0;player_clicks=1;agent_exit=$exit;game_exit=$origin.ExitCode}
}
