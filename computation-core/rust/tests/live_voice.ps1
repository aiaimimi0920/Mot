# Count game-side delivery signals (including background ticks), never dialogue.
function Test-VoiceTrial {
    $hash=(Get-FileHash "$crate/target/debug/mot-companiond.exe").Hash
    if ($hash -ne 'F1B033E37F25CA81EA5A32B53DC51737741846F903D675A03C1385CD26B7CD2C'){throw 'unexpected candidate'}
    Start-TestAgent
    $steps=@();$endTurn=0;$epoch=$null;$terminalCue=$null
    if ($VoiceTrial -eq 'denied'){
        $open=Send-Control @{op='open'}
        Wait-Until {Pending scope_prompts} 'player grant decision'
        $p=@(Pending scope_prompts)
        if ($p.Count -ne 1 -or $p[0].scope.slot_id -ne $slot){throw 'unexpected prompt'}
        Decide 'decide-scope' @{prompt_id=$p[0].prompt_id;approved=$false;remember_auto_join=$false}
        try {$null=Receive-Control $open;throw 'decline did not block session'}
        catch {if ($_.Exception.Message -ne 'control: permission_denied'){throw}}
        Expect-ControlError @{op='observe'} 'not_connected'
        Start-Sleep -Milliseconds 5500
        if ((Recovery-ActiveSession) -or (Pending queue_prompts)){throw 'unexpected active grant or queue'}
    }else{
        $null=Open-TestSession
        if ($VoiceTrial -eq 'quiet'){
            $r=Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})
            if (!$r.saved){throw 'quiet not selected'}
        }
        $first=View-TestFrame
        if ($first.turn -ne 0 -or $first.suggestion -or $first.chat_error){throw 'bad opening'}
        if ($VoiceTrial -eq 'warm' -and $first.companion.reason -ne 'first_public_view'){throw 'missing opening cue'}
        $epoch=$first.epoch
        [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
        $v=View-TestFrame
        while ($v.status -eq 'Playing'){
            if ($steps.Count -ge 48 -or !$v.suggestion.ticket){throw 'no safe progress'}
            $a=Confirm-TestSuggestion $v.suggestion.ticket
            $next=View-TestFrame
            if (!$a.prompt -or $next.rev -le $v.rev -or $next.turn -ne $v.turn+1 -or $next.epoch -ne $epoch -or $next.chat_error){throw 'invalid confirmed step'}
            $steps+=$a.receipt.queue_id
            $v=$next
        }
        if ($v.status -ne 'Won' -or $v.suggestion -or $steps.Count -lt 4){throw 'no public win'}
        $endTurn=$v.turn
        $terminalCue=$v.companion.reason # Can be consumed by the automatic tick.
        if ($terminalCue -and $terminalCue -ne 'public_win'){throw 'wrong terminal cue'}
        $repeat=View-TestFrame
        if ($repeat.status -ne 'Won' -or $repeat.companion -or $repeat.chat_delivered -or $repeat.suggestion){throw 'terminal replay'}
    }
    $null=Receive-Control (Send-Control @{op='stop'})
    if (!$agent.WaitForExit(6000) -or $agent.ExitCode){throw 'agent stop failed'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'game stop failed'}
    $events=@();$moves=0
    foreach ($line in [IO.File]::ReadLines("$work/game.log")){
        if ($line.StartsWith('G2A_SOKOBAN_MOVE: ')){$moves++}
        if ($line.StartsWith('VOICE_EVENT ')){
            if ($line -notmatch '^VOICE_EVENT (\d+) ([01]) 1$'){throw 'wrong audience or invalid delivery'}
            $events+=@{turn=[int]$Matches[1];won=($Matches[2] -eq '1')}
        }
    }
    if ($steps.Count -ne $moves -or @($steps|Sort-Object -Unique).Count -ne $moves){throw 'approval/effect mismatch'}
    if ($VoiceTrial -eq 'denied'){
        if ($events.Count -or $moves){throw 'denied trial had effects'}
    }else{
        $wins=@($events|Where-Object {$_.won})
        $opening=@($events|Where-Object {$_.turn -eq 0})
        if ($wins.Count -ne 1 -or $wins[0].turn -ne $endTurn){throw 'expected exactly one delivery at victory'}
        if ($VoiceTrial -eq 'quiet' -and $events.Count -ne 1){throw 'quiet spoke outside victory'}
        if ($VoiceTrial -eq 'warm'){
            if ($opening.Count -ne 1){throw 'warm greeting count'}
            $longest=0;$run=0
            for($i=1;$i -lt $endTurn;$i++){
                $at=@($events|Where-Object {$_.turn -eq $i})
                if ($at.Count -gt 1){throw 'duplicate progress'}
                if ($at.Count){$run=0}else{$run++;$longest=[Math]::Max($longest,$run)}
            }
            if ($longest -lt 2){throw 'no consecutive silent steps'}
        }
    }
    [ordered]@{source='real-headless-godot-loopback-hub';mode=$VoiceTrial;sha256=$hash;epoch=$epoch;turns=$endTurn;confirmed=$steps.Count;game_moves=$moves;deliveries=$events;terminal_cue_on_pull=$terminalCue;agent_exit=$agent.ExitCode;game_exit=$origin.ExitCode}
}
