# Field Trials has no in-Hub reset button. Reopen the staged game normally,
# with the same dedicated Hub and slot. Never derive a choice from game logs.
function Assert-LossDenied($request) {
    $call=Send-Control $request
    try {
        if (!$call.task.Wait(6000)){throw 'revocation check timed out'}
        $r=$call.task.Result | ConvertFrom-Json
        if (($r.PSObject.Properties.Name -join ',') -notin 'error,ok','ok,error' -or
            $r.ok -isnot [bool] -or $r.ok -or $r.error -notin 'revoked','permission_denied','not_connected'){
            throw 'expected an error-only denial'
        }
        $r.error
    } finally {$call.client.Dispose()}
}
function Test-LossRejoin {
    $hash=(Get-FileHash "$crate/target/debug/mot-companiond.exe").Hash
    if ($hash -ne 'F1B033E37F25CA81EA5A32B53DC51737741846F903D675A03C1385CD26B7CD2C'){throw 'wrong debug candidate'}
    Start-TestAgent
    $hash=$agentSha
    $grants=@(Open-TestSession)
    $first=View-TestFrame
    if ($first.status -ne 'Playing' -or $first.turn -ne 0 -or !$first.chat_delivered -or $first.companion.reason -ne 'first_public_view'){throw 'missing warm welcome'}
    Expect-ControlError @{op='remember';key='milestone';value='shared_retry';consent=$true} 'milestone_not_observed'
    Expect-ControlError @{op='remember';key='style';value='quiet'} 'consent_required'
    if (Test-Path "$work/memory.sqlite*"){throw 'unconsented database'}
    if ($SceneRecall){$null=Next-PlayerFrame $first}else{$a=Confirm-TestSuggestion $first.suggestion.ticket}
    $saved=Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})
    if (!$saved.saved){throw 'quiet preference not saved'}
    $null=Receive-Control (Send-Control @{op='close'})
    $grants+=Open-TestSession
    $mid=View-TestFrame
    if ($mid.turn -ne 1 -or $mid.status -ne 'Playing' -or $mid.companion -or $mid.chat_delivered){throw 'quiet midgame mismatch'}
    if ($SceneRecall){
        $end=Next-PlayerFrame $mid
        $b=@{session=Recovery-ActiveSession}
    }else{
        $b=Confirm-TestSuggestion $mid.suggestion.ticket
        $end=View-TestFrame
    }
    # A completed queue can precede the Hub's next public frame. Only pull
    # again while still on the confirmed frame; never replay the action.
    for ($i=0;$end.turn -eq $mid.turn -and $i -lt 3;$i++){
        Start-Sleep -Milliseconds 1150
        $end=View-TestFrame
    }
    if ($end.status -ne 'Lost' -or $end.turn -ne 2 -or $end.epoch -ne $first.epoch -or $end.suggestion){throw 'no real loss'}
    $repeat=View-TestFrame
    if ($repeat.status -ne 'Lost' -or $repeat.companion -or $repeat.chat_delivered){throw 'repeated loss feedback'}
    Expect-ControlError @{op='remember';key='milestone';value='shared_retry'} 'consent_required'
    if ($ReviewedLearning){$learning=Test-LossReview $repeat}
    if (!$b.session -or $b.session -ne (Recovery-ActiveSession)){throw 'ambiguous grant to revoke'}
    Decide 'revoke-session' @{session_id=$b.session}
    $denied=[ordered]@{observe=Assert-LossDenied @{op='observe'};memory=Assert-LossDenied @{op='memory'};write=Assert-LossDenied @{op='remember';key='milestone';value='shared_retry';consent=$true}}
    if ($ReviewedLearning){
        $denied.review=Assert-LossDenied @{op='review_learning'}
        if ($SceneRecall){$denied.recall=Assert-LossDenied @{op='ask_retry'}}
        $denied.approve=Assert-LossDenied @{op='decide_learning';ticket=$learning.ticket;approved=$true}
        $health=Receive-Control (Send-Control @{op='health'})
        if ($health.session -ne 'needs_grant'){throw 'health retained revoked session'}
    }
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'first game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $quiet=@($lines -match '^TRIAL_QUIET ')
    $effects=@($lines -match '^TRIAL_EFFECT ').Count
    $expectedEffects=if ($SceneRecall){0}else{2}
    if ($effects -ne $expectedEffects -or @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 2 -or
        $lines -contains 'TRIAL_CHAT_WRONG_AUDIENCE' -or $quiet.Count -ne 1 -or $quiet[0] -ne 'TRIAL_QUIET public_loss 2'){throw 'unexpected game-side loss, chat or effect count'}
    foreach ($name in 'registration.ready','stop.fixture'){[IO.File]::Move("$game/$name","$work/first-$name")}
    if ($SceneRecall){
        if (@($lines -match '^HINT_PLAYER_STEP ').Count -ne 2){throw 'manual loss not observed'}
        foreach ($i in 0,1){[IO.File]::Move("$game/player-step-$i","$work/first-player-step-$i")}
    }
    $next=Launch $Godot "--headless --path `"$game`" --log-file `"$work/rejoin.log`" -- --hub" $originEnv 'rejoin'
    Wait-Until {if ($next.HasExited -or (Test-Path "$game/registration.failed")){throw 'rejoin registration failed'};Test-Path "$game/registration.ready"} 'fresh game registration'
    $denied.new_game=Assert-LossDenied @{op='observe'}
    if (Recovery-ActiveSession){throw 'unexpected active grant'}
    $exits=@(Stop-EpochCandidate)
    Start-TestAgent
    $grants+=Open-TestSession
    if ($grants.Count -ne 3 -or $grants -contains $null -or @($grants|Sort-Object -Unique).Count -ne 3){throw 'expected three independent player grants'}
    $fresh=View-TestFrame
    $memory=Receive-Control (Send-Control @{op='memory'})
    if ($ReviewedLearning){
        Expect-ControlError @{op='decide_learning';ticket=$learning.ticket;approved=$true} 'invalid_review'
        $learning.Remove('ticket')
    }
    $expectedMilestone=if ($SceneRecall){'shared_retry'}else{$null}
    if ($fresh.epoch -le $end.epoch -or $fresh.status -ne 'Playing' -or $fresh.turn -ne 0 -or !$fresh.suggestion.ticket -or
        ((!$SceneRecall -and $fresh.suggestion.reason -ne 'first_current_legal_choice') -or ($SceneRecall -and $fresh.suggestion.reason -ne 'visible_gauge_choice')) -or $fresh.companion -or $fresh.chat_delivered -or
        $memory.style -ne 'quiet' -or $memory.PSObject.Properties.Name -notcontains 'milestone' -or $expectedMilestone -ne $memory.milestone){throw 'rejoin frame or selected memory mismatch'}
    if ($SceneRecall -and $null -ne (Read-RetryReply)){throw 'quiet recall leaked'}
    # Revoking the Hub session above blocked use without deleting a fact.
    # Now the authorized player separately withdraws that specific preference.
    $forgot=Receive-Control (Send-Control @{op='forget';key='style'})
    if (!$forgot.deleted){throw 'style withdrawal not acknowledged'}
    if ($SceneRecall){
        $reply=Read-RetryReply
        $digest=[Security.Cryptography.SHA256]::Create()
        try {$replyHash=[BitConverter]::ToString($digest.ComputeHash($utf8.GetBytes([string]$reply))).Replace('-','')}finally{$digest.Dispose()}
        if ($replyHash -ne '1BA898DD93ABCBFF56E8E3A7BF05EEC8A95EED694E2C57DC7E1E63C962DDF63E'){throw 'wrong reviewed retry reply'}
        if (!(Receive-Control (Send-Control @{op='forget';key='milestone'})).deleted){throw 'milestone deletion failed'}
        if ($null -ne (Read-RetryReply)){throw 'deleted recall leaked'}
        $learning.recall=@{reply=$reply;quiet_reply=$null;after_delete=$null}
    }
    $exits+=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$next.WaitForExit(10000) -or $next.ExitCode -ne 0){throw 'second game shutdown failed'}
    if (@([IO.File]::ReadAllLines("$work/rejoin.log") -match '^TRIAL_(CHAT|EFFECT|QUIET)').Count){throw 'unexpected rejoin side effect'}
    foreach ($name in 'registration.ready','stop.fixture'){[IO.File]::Move("$game/$name","$work/second-$name")}
    $third=Launch $Godot "--headless --path `"$game`" --log-file `"$work/after-forget.log`" -- --hub" $originEnv 'after-forget'
    Wait-Until {if ($third.HasExited -or (Test-Path "$game/registration.failed")){throw 'third game registration failed'};Test-Path "$game/registration.ready"} 'third game registration'
    Start-TestAgent
    $newGrant=Open-TestSession
    if (!$newGrant -or $grants -contains $newGrant){throw 'expected a new player grant after withdrawal'}
    $grants+=$newGrant
    $welcome=View-TestFrame
    $restored=Receive-Control (Send-Control @{op='memory'})
    if ($SceneRecall -and ($null -ne $restored.milestone -or $null -ne (Read-RetryReply))){throw 'deleted milestone revived'}
    if ($restored.PSObject.Properties.Name -notcontains 'style' -or $null -ne $restored.style -or
        $welcome.epoch -le $fresh.epoch -or $welcome.turn -ne 0 -or $welcome.status -ne 'Playing' -or
        !$welcome.chat_delivered -or $welcome.companion.reason -ne 'first_public_view'){throw 'withdrawn preference still applied or no default welcome'}
    $again=View-TestFrame
    if ($again.epoch -ne $welcome.epoch -or $again.turn -ne 0 -or $again.chat_delivered -or $again.companion){throw 'default welcome repeated'}
    $exits+=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$third.WaitForExit(10000) -or $third.ExitCode -ne 0){throw 'third game shutdown failed'}
    $thirdLines=[IO.File]::ReadAllLines("$work/after-forget.log")
    $thirdChats=@($thirdLines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count
    if ($thirdChats -ne 1 -or @($thirdLines -match '^TRIAL_(EFFECT|QUIET|CHAT_WRONG_AUDIENCE)').Count){throw 'unexpected third game delivery or action'}
    $result=[ordered]@{source='headless-live-field-trials';exe_sha256=$hash;statuses=@($first.status,$mid.status,$end.status,$fresh.status);
        turns=@($first.turn,$mid.turn,$end.turn,$fresh.turn);epochs=@($end.epoch,$fresh.epoch);revs=@($first.rev,$mid.rev,$end.rev,$fresh.rev);
        grant_count=$grants.Count;approved_queue_ids=@($a.receipt.queue_id,$b.receipt.queue_id);game_effect_counts=@(2,0);
        player_only_messages=@(2,0);loss_cue=$quiet[0];loss_cue_count=$quiet.Count;denials=$denied;style_after_restart=$memory.style;
        milestone_after_restart=$memory.milestone;new_advice=$fresh.suggestion.reason;agent_exits=$exits;game_exits=@($origin.ExitCode,$next.ExitCode,$third.ExitCode);
        after_style_withdrawal=@{epoch=$welcome.epoch;rev=$welcome.rev;turn=$welcome.turn;style=$restored.style;reason=$welcome.companion.reason;player_only_messages=$thirdChats;repeated_chat=$again.chat_delivered;effects=0}}
    if ($SceneRecall){$result.approved_queue_ids=@();$result.game_effect_counts=@($effects,0);$result.player_clicks=2}
    if ($ReviewedLearning){$result.learning=$learning}
    $result
}
