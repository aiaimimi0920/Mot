# Dot-sourced by live.ps1. Only the test player has the trusted Dashboard headers.
function Start-TestAgent {
    $script:token=[guid]::NewGuid().ToString('N')
    $settings=@{MOT_SLOT=$slot;MOT_CORE_ADDR=([uri]$pair.core_url).Authority;MOT_CORE_TOKEN=$pair.core_token;MOT_COMPANION_TOKEN=$token;MOT_LISTEN='127.0.0.1:0';MOT_MEMORY_DB="$work/memory.sqlite"}
    if ($AdviceLimits){$settings.MOT_SOKOBAN_SEARCH_STATES='32'}
    $binary=if($PlayerHint){"$crate/target/player-hint/mot-companiond.exe"}elseif($ReviewedLearning -or $ResidentRecovery -or $LedgerCrash){"$crate/target/companion/mot-companiond.exe"}else{"$crate/target/debug/mot-companiond.exe"}
    if ($SceneRecall){$binary="$crate/target/scene-recall/mot-companiond.exe"}
    if ($HealthyPair){$binary="$crate/target/grant-check/mot-companiond.exe"}
    if ($Teammate){$binary="$crate/target/teammate/mot-companiond.exe"}
    if ($ChestHintRegression){$binary="$crate/target/chest-service/mot-companiond.exe"}
    if ($ChestHintRegression -and $env:MOT_TEST_CHEST_PROFILE -ceq 'chest-panel'){$binary="$crate/target/chest-panel/mot-companiond.exe"}
    if ($ProfilePair){$binary=$profileExe;$settings.MOT_MEMORY_DB="$work/$profileName.sqlite"}
    if ($Presence){$binary="$crate/target/presence/mot-companiond.exe"}
    if ($SessionOrder -or $AgentCrash){$binary="$crate/target/catalog/mot-companiond.exe"}
    if ($NextStep){$binary="$binRoot/target/next-step/mot-companiond.exe"}
    if ($UnifiedCandidate){$binary="$crate/target/scene-recall/mot-companiond.exe"}
    if ($PaceUI){
        $binary="$crate/target/field-pace/mot-companiond.exe"
        if($originEnv.MOT_TEST_RELEARN -or $originEnv.MOT_TEST_JOURNEY -or $env:MOT_TEST_PACE_PROFILE -cin 'player-steps','goal-replan','effect-estimate'){$binary="$crate/target/debug/mot-companiond.exe"}
        if ($follow -and $followBuild -cne 'current') {
            $kit=$suite.history[$followBuild]
            if ($kit.id -cnotmatch '^[0-9a-f]{32}$') {throw 'invalid local kit id'}
            $binary="$crate/target/test-$($kit.id).local-kit/mot-companiond.exe"
        }
        if($TenRounds){$binary="$crate/target/ten-local/mot-companiond.exe"}
        if($TenRounds -and $env:MOT_TEST_PACE_PROFILE -cin 'arch-local','recipe-local','exchange-local'){$binary="$crate/target/$env:MOT_TEST_PACE_PROFILE/mot-companiond.exe"}
        $settings.MOT_MEMORY_DB="$work/$profileName.sqlite"
        $settings.MOT_FIELD_PANEL_TOKEN=$originEnv.MOT_FIELD_PANEL_TOKEN
    }
    $script:agentSha=(Get-FileHash -LiteralPath $binary).Hash
    if ($follow -and $followBuild -cne 'current' -and $agentSha -cne $kit.sha256) {throw 'wrong historical Agent'}
    if ($UnifiedCandidate -and $agentSha -ne '6479D378269A51E7CAA881F940D462E03BA22DAECD983BA1A3E3622A05DC0480'){throw 'unified candidate SHA mismatch'}
    $script:agent=Launch $binary '' $settings
    $ready=$agent.StandardOutput.ReadLineAsync()
    if (!$ready.Wait(5000) -or $ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw 'Agent startup failed'}
    $script:port=[int]$Matches[1]
}
function Open-TestSession {
    $open=Send-Control @{op='open'}
    Wait-Until {$open.task.IsCompleted -or (Pending scope_prompts)} 'scope prompt'
    $promptId=$null
    if (!$open.task.IsCompleted) {
        $p=@(Pending scope_prompts)[0]
        $promptId=$p.prompt_id
        Decide 'decide-scope' @{prompt_id=$promptId;approved=$true;remember_auto_join=$false}
    }
    $null=Receive-Control $open
    if (($Sokoban -or $SessionSwitch) -and !$promptId){throw 'fresh scope prompt missing'}
    $promptId
}
function Confirm-TestSuggestion($ticket) {
    if (!$ticket){throw 'no suggested ticket to confirm'}
    # Respect the Hub's pull interval before confirm revalidates the frame.
    Start-Sleep -Milliseconds 1150
    $confirm=Send-Control @{op='confirm';ticket=$ticket}
    Wait-Until {$confirm.task.IsCompleted -or (Pending queue_prompts)} 'confirmation'
    $p=$null
    if (!$confirm.task.IsCompleted) {
        $p=@(Pending queue_prompts)[0]
        Decide 'decide-queue' @{session_id=$p.session_id;queue_id=$p.queue_id;queue_digest=$p.queue_digest;fingerprint=$p.fingerprint;approved=$true}
    }
    $r=Receive-Control $confirm
    if ($r.queue_state -ne 'completed' -or $r.step_state -ne 'succeeded'){throw 'no successful receipt'}
    if ($ExplicitLoopback -and (!$p -or $p.queue_id -ne $r.queue_id)){throw 'matching Hub prompt missing'}
    @{receipt=$r;prompt=[bool]$p;session=$p.session_id}
}
function View-TestFrame {
    # Only retry read-only resource_limit, never confirmation or submission.
    for ($i=0;$i -lt 4;$i++) {
        try {return (Receive-Control (Send-Control @{op='observe'}))}
        catch {if ($_.Exception.Message -ne 'control: resource_limit' -or $i -eq 3){throw};Start-Sleep -Milliseconds 1150}
    }
}
function Expect-ControlError($request,$code) {
    try {$null=Receive-Control (Send-Control $request)}
    catch {if ($_.Exception.Message -eq "control: $code"){return};throw}
    throw "expected refusal: $code"
}
function Restart-TestAgent {
    $null=Receive-Control (Send-Control @{op='close'})
    $agent.Kill()
    if (!$agent.WaitForExit(5000)){throw 'old Agent still running'}
    Start-TestAgent
}
function Test-SessionSwitch($first,$firstAction,$firstPrompt) {
    $agentIds=@($agent.Id)
    $prompts=@($firstPrompt)
    $after=View-TestFrame
    if ($after.turn -ne $first.turn+1 -or $after.suggestion.reason -ne 'newly_available_choice'){throw 'missing adjacent-frame advice in session A'}
    Expect-ControlError @{op='remember';key='style';value='quiet'} 'consent_required'
    if (Test-Path "$work/memory.sqlite"){throw 'unconsented DB write'}
    $null=Receive-Control (Send-Control @{op='close'})
    # B: identical process, game, epoch, revision and turn; only the session changes.
    $prompts+=Open-TestSession
    $fresh=View-TestFrame
    if ($fresh.epoch -ne $after.epoch -or $fresh.rev -ne $after.rev -or $fresh.turn -ne $after.turn -or
        $fresh.suggestion.reason -ne 'first_current_legal_choice' -or !$fresh.chat_delivered -or $fresh.companion.reason -ne 'first_public_view'){throw 'session B retained previous round context or cooldown'}
    Expect-ControlError @{op='confirm';ticket=$after.suggestion.ticket} 'invalid_confirmation'
    $repeat=View-TestFrame
    if ($repeat.companion -or $repeat.chat_delivered -or $repeat.suggestion.ticket -ne $fresh.suggestion.ticket){throw 'repeat or stale ticket disturbed current suggestion'}
    $saved=Receive-Control (Send-Control @{op='remember';key='style';value='quiet';consent=$true})
    if (!$saved.saved -or !(Test-Path "$work/memory.sqlite")){throw 'consented preference not saved'}
    Restart-TestAgent
    $agentIds+=$agent.Id
    $prompts+=Open-TestSession
    $memory=Receive-Control (Send-Control @{op='memory'})
    $quiet=View-TestFrame
    if ($memory.style -ne 'quiet' -or $quiet.companion -or $quiet.chat_delivered -or $quiet.turn -ne $fresh.turn){throw 'restarted Agent did not honor quiet'}
    $secondAction=Confirm-TestSuggestion $quiet.suggestion.ticket
    if ($firstAction.session -eq $secondAction.session){throw 'action sessions not distinct'}
    $end=View-TestFrame
    for ($i=0;$end.turn -eq $quiet.turn -and $i -lt 3;$i++){
        Start-Sleep -Milliseconds 1150
        $end=View-TestFrame
    }
    $terminalReason=@{'Won'='public_win';'Lost'='public_loss'}[$end.status]
    if ($end.turn -ne $quiet.turn+1 -or !$terminalReason -or $end.chat_error -or
        ($end.companion -and (!$end.chat_delivered -or $end.companion.reason -ne $terminalReason -or $end.companion.text.Length -gt 14))){
        throw "unexpected terminal observation: turn=$($end.turn) status=$($end.status) reason=$($end.companion.reason) delivered=$($end.chat_delivered) error=$($end.chat_error)"
    }
    $endRepeat=View-TestFrame
    if ($endRepeat.companion -or $endRepeat.chat_delivered){throw 'repeated terminal feedback'}
    $deleted=Receive-Control (Send-Control @{op='forget';key='style'})
    if (!$deleted.deleted){throw 'forget failed'}
    Restart-TestAgent
    $agentIds+=$agent.Id
    $prompts+=Open-TestSession
    $empty=Receive-Control (Send-Control @{op='memory'})
    if ($null -ne $empty.style -or $null -ne $empty.milestone){throw 'deleted fact resurrected'}
    if (@($agentIds|Select-Object -Unique).Count -ne 3 -or @($prompts|Select-Object -Unique).Count -ne 4){throw 'expected three processes and four independent authorizations'}
    @{hub_pid=$hub.Id;godot_pid=$origin.Id;agent_pids=$agentIds;scope_prompts=$prompts;epoch=$after.epoch;switch_rev=$after.rev;
      previous_advice=$after.suggestion.reason;fresh_advice=$fresh.suggestion.reason;stale_ticket_rejected=$true;
      no_db_before_consent=$true;style_after_restart=$memory.style;quiet_open_silent=$true;
      terminal_status=$end.status;terminal_reason=$terminalReason;
      deleted_style_after_restart=$empty.style;second_turn=$end.turn;second_receipt=$secondAction.receipt}
}
