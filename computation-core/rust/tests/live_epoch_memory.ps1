# Two real boards, one Hub and namespace. Only the fixture player grants scope.
function Start-EpochCandidate {
    $script:agent=Launch $exe 'start' $settings
    $ready=$agent.StandardOutput.ReadLineAsync()
    Wait-Until {if ($agent.HasExited -or $ready.IsCompleted){throw 'expected a fresh grant'};Pending scope_prompts} 'epoch candidate grant'
    $pending=@(Pending scope_prompts)
    if ($pending.Count -ne 1 -or !$pending[0].prompt_id){throw 'ambiguous grant'}
    Decide 'decide-scope' @{prompt_id=$pending[0].prompt_id;approved=$true;remember_auto_join=$false}
    if (!$ready.Wait(6000) -or $ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw 'missing candidate listener'}
    $script:port=[int]$Matches[1]
    $pending[0].prompt_id
}
function Stop-EpochCandidate {
    $r=Receive-Control (Send-Control @{op='stop'})
    if (!$r.stopped -or !$agent.WaitForExit(6000) -or $agent.ExitCode -ne 0){throw 'candidate stop failed'}
    $agent.ExitCode
}
function Test-EpochMemory {
    $exe="$crate/target/local-candidate/mot-companiond.exe"
    $expected='2D0A5372704E91193A00D4B820ED5514AF7CE2D8B9712D0DCBE2E40D61D4F7F6'
    if ($WorkshopDebug){
        $exe="$crate/target/debug/mot-companiond.exe"
        $expected='F1B033E37F25CA81EA5A32B53DC51737741846F903D675A03C1385CD26B7CD2C'
    }
    $hash=(Get-FileHash -LiteralPath $exe).Hash
    if ($hash -ne $expected){throw 'wrong candidate'}
    $token=[guid]::NewGuid().ToString('N')
    $settings=@{MOT_SLOT=$slot;MOT_CORE_ADDR=([uri]$pair.core_url).Authority;MOT_CORE_TOKEN=$pair.core_token;MOT_COMPANION_TOKEN=$token;MOT_LISTEN='127.0.0.1:0';MOT_MEMORY_DB="$work/memory.sqlite";MOT_LONG_TERM_MEMORY='explicit_consent';MOT_ASSIST_MODE='confirm_only'}
    $grants=@(Start-EpochCandidate)
    $ids=@($agent.Id)
    $first=View-TestFrame
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $old=View-TestFrame
    if (!$old.suggestion.ticket -or $first.turn -ne 0 -or !$first.chat_delivered){throw 'missing first-round observation'}
    Expect-ControlError @{op='remember';key='style';value='warm'} 'consent_required'
    if (Test-Path "$work/memory.sqlite*"){throw 'unconsented storage'}
    $saved=Receive-Control (Send-Control @{op='remember';key='style';value='warm';consent=$true})
    if (!$saved.saved){throw 'save failed'}
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'first board stop failed'}
    foreach($name in 'registration.ready','player-command.fixture','stop.fixture'){
        [IO.File]::Move("$game/$name","$work/level1-$name")
    }
    $env2=$originEnv.Clone();$env2.G2A_SOKOBAN_LEVEL='2'
    $second=Launch $Godot "--headless --path `"$game`" --log-file `"$work/level2.log`"" $env2 'level2'
    Wait-Until {if ($second.HasExited -or (Test-Path "$game/registration.failed")){throw 'second board failed'};Test-Path "$game/registration.ready"} 'second registration'
    $grants+=Open-TestSession
    $fresh=View-TestFrame
    if ($fresh.epoch -le $first.epoch -or $fresh.turn -ne 0 -or $fresh.suggestion -or !$fresh.chat_delivered -or $fresh.companion.reason -ne 'first_public_view'){throw 'missing fresh second round'}
    [IO.File]::WriteAllText("$game/player-command.fixture",'',$utf8)
    $current=View-TestFrame
    if (!$current.suggestion.ticket -or $current.suggestion.ticket -eq $old.suggestion.ticket){throw 'missing distinct current draft'}
    Expect-ControlError @{op='confirm';ticket=$old.suggestion.ticket} 'invalid_confirmation'
    $across=Receive-Control (Send-Control @{op='memory'})
    if ($across.style -ne 'warm'){throw 'second board did not retain first namespace preference'}
    $exits=@(Stop-EpochCandidate)
    $grants+=Start-EpochCandidate
    $ids+=$agent.Id
    $restored=Receive-Control (Send-Control @{op='memory'})
    if ($restored.style -ne 'warm'){throw 'preference lost on restart'}
    $session=Recovery-ActiveSession
    if (!$session){throw 'no active grant'}
    Decide 'revoke-session' @{session_id=$session}
    try {$null=Receive-Control (Send-Control @{op='memory'});throw 'revoked memory accessible'}
    catch {if ($_.Exception.Message -notin 'control: revoked','control: not_connected'){throw};$blocked=$_.Exception.Message}
    $grants+=Open-TestSession
    $regranted=Receive-Control (Send-Control @{op='memory'})
    if ($regranted.style -ne 'warm'){throw 'memory not restored on fresh grant'}
    $null=Receive-Control (Send-Control @{op='forget';key='style'})
    $exits+=Stop-EpochCandidate
    $grants+=Start-EpochCandidate
    $ids+=$agent.Id
    $empty=Receive-Control (Send-Control @{op='memory'})
    if ($empty.PSObject.Properties.Name -notcontains 'style' -or $null -ne $empty.style){throw 'delete not durable'}
    $exits+=Stop-EpochCandidate
    if (@($grants|Sort-Object -Unique).Count -ne 5){throw 'reused grant'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$second.WaitForExit(10000) -or $second.ExitCode -ne 0){throw 'second board stop failed'}
    foreach ($log in 'game.log','level2.log'){
        $lines=[IO.File]::ReadAllLines("$work/$log")
        if (@($lines -match '^G2A_SOKOBAN_MOVE:|^TRIAL_CHAT_WRONG_AUDIENCE').Count -or @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1){throw 'unexpected game effects'}
    }
    [ordered]@{source='headless-live';slot=$slot;exe_sha256=$hash;hub_pid=$hub.Id;godot_pids=@($origin.Id,$second.Id);game_exits=@($origin.ExitCode,$second.ExitCode);epochs=@($first.epoch,$fresh.epoch);turns=@($first.turn,$fresh.turn);revs=@($first.rev,$fresh.rev);agent_pids=$ids;agent_exits=$exits;scope_prompts=$grants;first_view_reason=$fresh.companion.reason;old_ticket_rejected=$true;style_second_board=$across.style;style_after_restart=$restored.style;revoked_read=$blocked;style_after_regrant=$regranted.style;style_after_delete_restart=$empty.style;remote_moves=0}
}
