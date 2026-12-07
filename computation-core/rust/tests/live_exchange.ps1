# No action API. The synthetic button driver is used only in the headless check.
function Test-ExchangeEntry {
    $profileName='exchange-fixture'
    Start-TestAgent
    if($exchangeEntry -ceq 'play'){
        $open=Send-Control @{op='open'}
        Wait-Until {Pending scope_prompts} 'fresh synthetic Hub grant'
        $prompt=@(Pending scope_prompts)[0]
        $yes=(Read-Host 'Allow the local companion in this synthetic session? Type YES') -ceq 'YES'
        Decide 'decide-scope' @{prompt_id=$prompt.prompt_id;approved=$yes;remember_auto_join=$false}
        if(!$yes){throw 'player declined scope; ending this local run'}
        $null=Receive-Control $open
    }elseif(!(Open-TestSession)){throw 'fresh synthetic grant missing'}
    [IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
    $reply=$null
    if($exchangeEntry -ceq 'play'){
        Write-Host 'Ask the companion or play using the game buttons. Close the game window to finish.'
        $origin.WaitForExit()
    }else{
        $view=View-TestFrame
        if($view.turn -ne 0 -or $view.suggestion.reason -cne 'public_coproduct_recovery'){throw 'unexpected initial public decision'}
        [IO.File]::WriteAllText("$game/pace-click-0-0",'Ask',$utf8)
        $read=[Diagnostics.Stopwatch]::StartNew()
        do {
            foreach($f in @(Get-ChildItem -LiteralPath $game -Filter 'pace-0-*.json' -File)){
                try{$label=([IO.File]::ReadAllText($f.FullName,$utf8)|ConvertFrom-Json).reply}catch{continue}
                if($label -ceq $view.suggestion.explanation -and $label.Contains($view.suggestion.choice)){$reply=$label;break}
            }
            if(!$reply){Start-Sleep -Milliseconds 80}
        }while(!$reply -and $read.Elapsed.TotalSeconds -lt 12)
        if(!$reply -or (Pending queue_prompts) -or (View-TestFrame).turn -ne 0){throw 'visible explanation or read-only flow mismatch'}
    }
    $agentExit=Stop-EpochCandidate
    if(!$origin.HasExited){[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)}
    if(!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'game did not exit cleanly'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    if(@($lines -match '^TRIAL_EFFECT').Count){throw 'unexpected remote action'}
    if($exchangeEntry -ceq 'check' -and @($lines -match '^TRIAL_CHAT_').Count){throw 'unsolicited game chat'}
    [ordered]@{source='Godot Field Trials / loopback Hub / local Rust';entry=$exchangeEntry;visible_reply=$reply;remote_moves=0;
        model_endpoint_configured=$false;agent_exit=$agentExit;game_exit=$origin.ExitCode;exe_sha256=$agentSha}
}
