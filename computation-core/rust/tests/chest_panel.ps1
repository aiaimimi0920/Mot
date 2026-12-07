# Only the independent player harness has the trusted Dashboard credential.
function Test-ChestPanel {
    $manual=$PanelCase -eq 'manual'
    $text=[IO.File]::ReadAllText("$PSScriptRoot/chest_panel_text.json",$utf8)|ConvertFrom-Json
    $script:noticeIndex=0
    function Notice($pattern,$seconds=20){
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do {
            if($origin.HasExited){throw 'game exited'}
            try{
                $line=[IO.File]::ReadAllText("$game/notice-$script:noticeIndex.txt",$utf8)
                if($line){$script:noticeIndex++;if($line -match $pattern){return}}
            }catch [IO.IOException]{}
            Start-Sleep -Milliseconds 80
        }while($clock.Elapsed.TotalSeconds -lt $seconds)
        throw "notice timeout: $pattern"
    }
    $script:click=0
    function Press($button){
        [IO.File]::WriteAllText("$game/click-$script:click",$button,$utf8);$script:click++
    }
    foreach($method in '#01','#02'){Player-Post 'policy-override' @{slot_id='slot-godot-demo';method_id=$method;actor='companion';policy='confirm'}}
    $key=[guid]::NewGuid().ToString('N')
    $exe="$crate/target/chest-panel/mot-companiond.exe"
    if($TenRounds){$exe="$crate/target/ten-local/mot-companiond.exe"}
    if($Architecture){$exe="$crate/target/$ArchitectureProfile/mot-companiond.exe"}
    $p=Child $exe 'start' @{MOT_CORE_ADDR=([uri]$m.core_url).Authority;MOT_CORE_TOKEN=$ct;MOT_COMPANION_TOKEN=$key;
        MOT_LISTEN='127.0.0.1:0';MOT_CHEST_PANEL_TOKEN=$gameEnv.MOT_CHEST_PANEL_TOKEN;MOT_SLOT='slot-godot-demo';MOT_ASSIST_MODE='chest_partner';MOT_LONG_TERM_MEMORY='off'}
    $err=$p.StandardError.ReadToEndAsync()
    Until {if($p.HasExited){throw 'daemon exited before grant'};Pending-Step 'scope_prompts'} 'explicit Hub scope'
    $pr=Pending-Step 'scope_prompts'
    $allow=!$manual -or (Read-Host 'Hub: allow companion approach/open and player-only chat for this synthetic game? Type YES') -ceq 'YES'
    Player-Post 'decide-scope' @{prompt_id=$pr.prompt_id;approved=$allow;remember_auto_join=$false}
    if(!$allow){Write-Host 'Scope declined. Ending this local run.';return}
    $ready=$p.StandardOutput.ReadLineAsync()
    if(!$ready.Wait(12000) -or $ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw 'no daemon ready'}
    $port=[int]$Matches[1]
    if(!$manual){
        # A local scene receives only the four-operation UI credential. Even
        # service health is outside it. Use a child scope, leaving admin key intact.
        $denied=& {$key=$gameEnv.MOT_CHEST_PANEL_TOKEN;Chest-Control 'health'}
        if($denied.ok -or $denied.error -cne 'unauthenticated'){throw 'unexpected panel authority'}
    }
    [IO.File]::WriteAllText($gameEnv.MOT_CHEST_PANEL_PORT_FILE,"$port",$utf8)
    $prompts=@();$stopped=$false
    function Decide-Partner($qp,$expected,$approve){
        if(!$qp.session_id -or !$qp.queue_digest -or @($qp.steps).Count -ne 1 -or $qp.steps[0].method_id -cne $expected -or $qp.steps[0].actor -cne 'companion' -or $qp.steps[0].args.target_id -cne 'chest_R'){throw 'unexpected prompt'}
        Player-Post 'decide-queue' @{session_id=$qp.session_id;queue_id=$qp.queue_id;queue_digest=$qp.queue_digest;fingerprint=$qp.fingerprint;approved=$approve}
    }
    if($manual){
        Write-Host 'Use the game invitation and decision buttons. Approve each Hub prompt separately here; then click the result button in game. Exit using the game Exit button.'
        while(!$origin.HasExited){
            $qp=Pending-Step 'queue_prompts'
            if($qp){
                $method=$qp.steps[0].method_id
                if($method -notin '#01','#02'){throw 'unexpected method'}
                $step=if($method -eq '#01'){'approach (no opening)'}else{'open the chest'}
                $yes=(Read-Host "Hub: allow companion to $step at chest_R? Type YES (other input declines)") -ceq 'YES'
                $fresh=Pending-Step 'queue_prompts'
                if($fresh -and $fresh.queue_id -ceq $qp.queue_id -and $fresh.session_id -ceq $qp.session_id -and $fresh.fingerprint -ceq $qp.fingerprint){
                    Decide-Partner $fresh $method $yes
                }else{Write-Host 'This prompt has ended. No decision sent.'}
            };Start-Sleep -Milliseconds 250
        }
    }else{
        Notice $text.idle
        foreach($method in '#01','#02'){
            Press 'Invite'
            if($method -eq '#01'){Notice $text.approach}else{Notice $text.open}
            if(Pending-Step 'queue_prompts'){throw 'invitation submitted action'}
            if($PanelCase -eq 'expired'){
                if($TenRounds){Notice $text.warning 32}
                Notice $text.expired 38;break
            }
            if($PanelCase -eq 'disconnect'){
                if(!(Chest-Control 'stop').ok -or !$p.WaitForExit(6000)){throw 'stop failed'}
                $stopped=$true;Press 'Agree';Notice $text.disconnect;break
            }
            if($PanelCase -eq 'decline' -and $method -eq '#02'){Press 'Decline';Notice $text.decline;break}
            Press 'DoubleAgree';Notice $text.waiting
            $qp=Pending-Step 'queue_prompts'
            if(!$qp -or $qp.queue_id -in $prompts){throw 'missing or repeated Hub queue'}
            $prompts+=$qp.queue_id
            if($PanelCase -eq 'cancel'){Press 'Cancel';Notice $text.cancel;break}
            if($PanelCase -eq 'revoke'){
                Player-Post 'revoke-session' @{session_id=$qp.session_id}
                Start-Sleep -Seconds 6
                Press 'Result';Notice $text.revoke;break
            }
            Decide-Partner $qp $method $true
            # Only synthetic player presses Result. Wait for daemon event observer;
            # a pending reply remains visible and permits another explicit click.
            Press 'Result'
            $pattern=if($method -eq '#01'){$text.arrived}else{$text.done}
            Notice $pattern
        }
    }
    if(!$stopped -and !(Chest-Control 'stop').ok){throw 'stop not acknowledged'}
    if(!$p.WaitForExit(6000) -or $p.ExitCode){throw 'daemon did not exit cleanly'}
    if($manual){return}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if(!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'game did not exit cleanly'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    if($TenRounds -and $PanelCase -eq 'expired' -and @($lines -match "^PANEL_NOTICE .*$($text.warning)").Count -ne 1){throw 'expected one expiry notice'}
    $moves=@($lines -match '^\[Origin\] #01 move_to executing').Count
    $opens=@($lines -match '^\[Origin\] #02 interact succeeded').Count
    $players=@($lines -match '^\[Origin\] #0[56] ').Count
    $chats=@($lines -match '^\[AI Companion -> player_only\]').Count
    $world=@($lines -match '^G2A_DEMO_WORLD: ' |ForEach-Object {$_.Substring(16)|ConvertFrom-Json})
    $sf=@($lines -match '^CHEST_SURFACE ' |ForEach-Object {$_.Substring(14)|ConvertFrom-Json})
    if(!$sf.Count -or !$world.Count -or $world[0].at_chest -ne $false -or $world[0].chest_opened -ne $false -or
        $moves -ne [int]($PanelCase -in 'success','decline') -or $opens -ne [int]($PanelCase -eq 'success') -or $players -or
        $world[-1].at_chest -ne [bool]$moves -or $world[-1].chest_opened -ne [bool]$opens -or $chats -ne ($moves+$opens) -or @($sf[-1].chat).Count -ne $chats){throw 'game/UI counters disagree'}
    $hub.Kill();$hub.WaitForExit()
    if(Test-Path "$work/companion.sqlite*"){throw 'unexpected local memory database'}
    $row=[ordered]@{case=$PanelCase;verdict='pass';panel_admin_health=$denied.error;memory_database_created=$false;notices=@($lines -match '^PANEL_NOTICE ');presses=@($lines -match '^PANEL_PRESS ');
        queues=$prompts;game_surface=$sf[-1];companion_moves=$moves;companion_opens=$opens;player_actions=$players;model_calls=0;
        final=$world[-1];rust_sha256=(Get-FileHash $exe).Hash;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;rust_exit=$p.ExitCode;godot_exit=$origin.ExitCode;owned_hub_cleanup_exit=$hub.ExitCode}
    [IO.File]::WriteAllText("$work/receipt.json",($row|ConvertTo-Json -Depth 7),$utf8)
}
