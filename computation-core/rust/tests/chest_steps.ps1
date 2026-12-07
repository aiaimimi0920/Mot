# Dot-sourced only inside the synthetic explicitly paired loopback harness.
function Player-Post($route,$body){
    $res=Invoke-RestMethod "$ui/trusted/$route" -Method Post -Headers $headers -TimeoutSec 4 -ContentType application/json -Body ($body|ConvertTo-Json -Compress)
    if (!$res.ok){throw "player decision failed: $route"}
}
function Pending-Step($kind){
    $items=@((Invoke-RestMethod "$ui/trusted/pending" -Headers $headers -TimeoutSec 4).$kind|Where-Object {$_})
    if ($items.Count -gt 1){throw 'ambiguous fixture prompt'}
    if ($items.Count){$items[0]}
}
function Partner-Line{
    $read=$p.StandardOutput.ReadLineAsync()
    if (!$read.Wait(15000) -or !$read.Result){throw "missing partner output: $($p.HasExited) $(if($p.HasExited){$stderr.Result})"}
    $read.Result|ConvertFrom-Json
}
function Test-ChestSteps{
    $exe="$crate/target/teammate/examples/chest_partner.exe"
    foreach($method in '#01','#02'){
        Player-Post 'policy-override' @{slot_id='slot-godot-demo';method_id=$method;actor='companion';policy='confirm'}
    }
    $p=Child $exe '' @{MOT_CORE_ADDR=([uri]$m.core_url).Authority;MOT_CORE_TOKEN=$ct}
    $stderr=$p.StandardError.ReadToEndAsync()
    Until {Pending-Step 'scope_prompts'} 'explicit scope'
    $pr=Pending-Step 'scope_prompts'
    Player-Post 'decide-scope' @{prompt_id=$pr.prompt_id;approved=$true;remember_auto_join=$false}
    $steps=@();$declines=0;$expectedError=''
    foreach($method in '#01','#02'){
        $offer=Partner-Line
        if ($offer.offer -cne $method -or $offer.actor -ne 'companion' -or $offer.target -ne 'chest_R' -or
            $offer.ticket -cnotmatch '^[a-f0-9]{32}$' -or (Pending-Step 'queue_prompts')){throw 'invalid local offer or premature queue'}
        if ($method -eq '#02' -and ($steps[0].queue_id -eq $offer.ticket -or $offer.rev -ne $steps[0].rev -or $offer.epoch -ne $steps[0].epoch)){throw 'second offer not bound to arrival'}
        if ($PartnerCase -eq 'unconfirmed'){
            $p.StandardInput.Close()
            $expectedError='not_confirmed'
            break
        }elseif ($PartnerCase -eq 'revoke'){
            $status=Invoke-RestMethod "$ui/trusted/status" -Headers $headers -TimeoutSec 4
            $sessions=@($status.sessions|Where-Object {$_.slot_id -eq 'slot-godot-demo' -and $_.state -eq 'active'})
            if ($sessions.Count -ne 1){throw 'no unique fixture session'}
            Player-Post 'revoke-session' @{session_id=$sessions[0].session_id}
            $expectedError='revoked|permission_denied|no_active_proof'
        }elseif ($PartnerCase -eq 'expired'){Start-Sleep -Seconds 31;$expectedError='expired'}
        elseif ($PartnerCase -eq 'changed'){
            [IO.File]::WriteAllText("$game/change.fixture",'',$utf8)
            Start-Sleep -Seconds 2;$expectedError='stale_context'
        }
        $bytes=$utf8.GetBytes("approve $method $($offer.ticket)`n")
        $p.StandardInput.BaseStream.Write($bytes,0,$bytes.Length);$p.StandardInput.BaseStream.Flush()
        if ($expectedError){break}
        Until {if ($p.HasExited){throw "candidate exited: $($stderr.Result)"};Pending-Step 'queue_prompts'} 'per-action Hub confirmation'
        $qp=Pending-Step 'queue_prompts'
        if ($qp.queue_id -ne $offer.ticket -or @($qp.steps).Count -ne 1 -or $qp.steps[0].actor -ne 'companion' -or
            $qp.steps[0].method_id -ne $method -or $qp.steps[0].args.target_id -ne 'chest_R'){throw 'wrong Hub prompt'}
        $approve=!($PartnerCase -eq 'decline_open' -and $method -eq '#02')
        Player-Post 'decide-queue' @{session_id=$qp.session_id;queue_id=$qp.queue_id;queue_digest=$qp.queue_digest;fingerprint=$qp.fingerprint;approved=$approve}
        if (!$approve){$declines++;$expectedError='declined';break}
        $r=Partner-Line
        if ($r.queue_id -ne $offer.ticket -or $r.receipt.method_id -ne $method -or $r.rev -le $offer.rev -or $r.epoch -ne $offer.epoch -or !$r.feedback){throw 'no matching new result'}
        $steps+=$r
    }
    if (!$p.WaitForExit(12000)){throw 'candidate shutdown timeout'}
    $err=$stderr.Result.Trim()
    if (($expectedError -and ($p.ExitCode -ne 1 -or $err -notmatch "^($expectedError)$")) -or (!$expectedError -and $p.ExitCode)){throw "unexpected candidate exit $($p.ExitCode): $err"}
    if ($p.StandardOutput.ReadToEnd().Trim() -or (Pending-Step 'queue_prompts')){throw 'unexpected extra response'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'game did not close normally'}
    $log=[IO.File]::ReadAllLines("$work/game.log")
    $frames=@($log -match '^G2A_DEMO_WORLD: '|ForEach-Object {$_.Substring(16)|ConvertFrom-Json})
    $moves=@($log -match '^\[Origin\] #01 move_to executing').Count
    $opens=@($log -match '^\[Origin\] #02 interact succeeded').Count
    $players=@($log -match '^\[Origin\] #0[56] ').Count
    $wantMove=[int]($PartnerCase -in 'success','decline_open');$wantOpen=[int]($PartnerCase -eq 'success')
    if (!$frames.Count -or $frames[0].at_chest -ne $false -or $frames[0].chest_opened -ne $false -or
        $moves -ne $wantMove -or $opens -ne $wantOpen -or $players -or $steps.Count -ne ($moves+$opens) -or
        $frames[-1].at_chest -ne [bool]$moves -or $frames[-1].chest_opened -ne [bool]$opens){throw 'game and receipts disagree'}
    $hub.Kill();$hub.WaitForExit()
    $sceneHash=(Get-FileHash "$game/scripts/main_scene.gd").Hash
    if($sceneHash -ne (Get-FileHash "$Release/GodotDemo/scripts/main_scene.gd").Hash){throw 'game source changed'}
    $r=[ordered]@{case=$PartnerCase;verdict='pass';steps=$steps;hub_declines=$declines;stop_reason=$err;move_actions=$moves;open_actions=$opens;player_actions=$players;model_calls=0;
        initial=$frames[0];final=$frames[-1];rust_exit=$p.ExitCode;godot_exit=$origin.ExitCode;owned_hub_cleanup_exit=$hub.ExitCode;
        rust_sha256=(Get-FileHash $exe).Hash;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;main_scene_sha256=$sceneHash}
    [IO.File]::WriteAllText("$work/receipt.json",($r|ConvertTo-Json -Depth 8),$utf8)
}
