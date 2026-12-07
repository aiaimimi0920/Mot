# Private synthetic player uses the normal authenticated daemon control socket.
function Chest-Control($op,$binding=$null){
    $c=[Net.Sockets.TcpClient]::new()
    try {
        $c.Connect('127.0.0.1',$port);$c.ReceiveTimeout=18000
        $stream=$c.GetStream()
        $body=@{op=$op;token=$key}
        if($binding){$body.binding=$binding}
        $bytes=$utf8.GetBytes(($body|ConvertTo-Json -Compress -Depth 6)+"`n")
        $stream.Write($bytes,0,$bytes.Length)
        $r=[IO.StreamReader]::new($stream,$utf8)
        $r.ReadLine()|ConvertFrom-Json
    }finally{$c.Dispose()}
}
function Test-ChestService{
    $steps=@();$replays=@();$bindingChecks=0;$reason=''
    $exe="$crate/target/chest-service/mot-companiond.exe"
    if($PaceChestRegression){$exe="$crate/target/field-pace/mot-companiond.exe"}
    foreach($method in '#01','#02'){
        Player-Post 'policy-override' @{slot_id='slot-godot-demo';method_id=$method;actor='companion';policy='confirm'}
    }
    $key=[guid]::NewGuid().ToString('N')
    $p=Child $exe 'start' @{MOT_CORE_ADDR=([uri]$m.core_url).Authority;MOT_CORE_TOKEN=$ct;MOT_COMPANION_TOKEN=$key;
        MOT_LISTEN='127.0.0.1:0';MOT_SLOT='slot-godot-demo';MOT_ASSIST_MODE='chest_partner';MOT_LONG_TERM_MEMORY='off'}
    $err=$p.StandardError.ReadToEndAsync()
    Until {if($p.HasExited){throw "no grant: $($err.Result)"};Pending-Step 'scope_prompts'} 'explicit player scope'
    $pr=Pending-Step 'scope_prompts'
    Player-Post 'decide-scope' @{prompt_id=$pr.prompt_id;approved=$true;remember_auto_join=$false}
    $ready=$p.StandardOutput.ReadLineAsync()
    if(!$ready.Wait(12000) -or $ready.Result -notmatch '^READY 127\.0\.0\.1:(\d+)$'){throw "service not ready: $(if($p.HasExited){$err.Result})"}
    $port=[int]$Matches[1]
    if(!(Chest-Control 'health').result.authorized){throw 'unhealthy service'}
    foreach($mth in '#01','#02'){
        $b=(Chest-Control 'chest_offer').result
        if($b.method -cne $mth -or $b.actor -cne 'companion' -or $b.target -cne 'chest_R' -or !$b.session -or !$b.ticket -or (Pending-Step 'queue_prompts')){throw 'bad offer or premature queue'}
        if($mth -eq '#02' -and ($b.rev -ne $steps[0].rev -or $b.epoch -ne $steps[0].epoch)){throw 'opening not bound to arrival'}
        if($DaemonCase -eq 'success'){
            foreach($field in 'session','epoch','rev','actor','target','method','ticket','slot'){
                $other=$b|ConvertTo-Json|ConvertFrom-Json
                $other.$field='different'
                if((Chest-Control 'chest_confirm' $other).error -ne 'wrong_binding' -or (Pending-Step 'queue_prompts')){throw "wrong $field accepted"}
                $bindingChecks++
            }
        }
        if($DaemonCase -eq 'changed'){
            [IO.File]::WriteAllText("$game/change.fixture",'',$utf8)
            Until {Test-Path "$game/change.ack"} 'public board update accepted'
        }elseif($DaemonCase -eq 'expired'){Start-Sleep -Seconds 31}
        elseif($DaemonCase -eq 'revoke'){Player-Post 'revoke-session' @{session_id=$b.session}}
        $r=Chest-Control 'chest_confirm' $b
        if($DaemonCase -in 'changed','expired','revoke'){
            $want=@{changed='^stale_context$';expired='^expired$';revoke='^(revoked|not_connected|permission_denied|no_active_proof)$'}[$DaemonCase]
            if($r.ok -or $r.error -notmatch $want){throw "unexpected rejection: $($r.error)"}
            $reason=$r.error;break
        }
        if(!$r.result.awaiting_player){throw "missing separate Hub approval: $($r.error)"}
        $replay=Chest-Control 'chest_confirm' $b
        if($replay.ok -or $replay.error -ne 'no_offer'){throw 'confirmation reusable'}
        $replays+=$replay.error
        $qp=Pending-Step 'queue_prompts'
        if($qp.queue_id -ne $b.ticket -or $qp.session_id -ne $b.session -or @($qp.steps).Count -ne 1 -or $qp.steps[0].method_id -ne $mth -or $qp.steps[0].actor -ne 'companion' -or $qp.steps[0].args.target_id -ne 'chest_R'){throw 'incorrect player prompt'}
        if($DaemonCase -eq 'cancel'){
            if(!(Chest-Control 'cancel').ok -or (Chest-Control 'chest_result' $b).error -ne 'not_connected'){throw 'cancel failed'}
            $reason='cancelled';break
        }
        $approve=!($DaemonCase -eq 'decline_open' -and $mth -eq '#02')
        Player-Post 'decide-queue' @{session_id=$qp.session_id;queue_id=$qp.queue_id;queue_digest=$qp.queue_digest;fingerprint=$qp.fingerprint;approved=$approve}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do{$r=Chest-Control 'chest_result' $b;if(!$r.result.awaiting_player){break};Start-Sleep -Milliseconds 80}while($timer.Elapsed.TotalSeconds -lt 15)
        if(!$approve){if($r.error -ne 'declined'){throw 'decline not honored'};$reason=$r.error;break}
        if(!$r.ok -or !$r.result.chat_delivered -or $r.result.receipt.state -ne 'succeeded' -or $r.result.queue_id -ne $b.ticket -or $r.result.rev -le $b.rev){throw "no game receipt/chat: $($r|ConvertTo-Json -Compress)"}
        $steps+=$r.result
        if((Chest-Control 'chest_result' $b).error -ne 'no_pending'){throw 'result replay'}
    }
    if(!(Chest-Control 'stop').ok -or !$p.WaitForExit(6000) -or $p.ExitCode){throw 'daemon stop failed'}
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if(!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'Godot stop failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $surfaces=@($lines -match '^CHEST_SURFACE ' |ForEach-Object {$_.Substring(14)|ConvertFrom-Json})
    $world=@($lines -match '^G2A_DEMO_WORLD: ' |ForEach-Object {$_.Substring(16)|ConvertFrom-Json})
    $moves=@($lines -match '^\[Origin\] #01 move_to executing').Count
    $opens=@($lines -match '^\[Origin\] #02 interact succeeded').Count
    $players=@($lines -match '^\[Origin\] #0[56] ').Count
    $chat=@($surfaces[-1].chat)
    $wantMove=[int]($DaemonCase -in 'success','decline_open');$wantOpen=[int]($DaemonCase -eq 'success')
    if(!$surfaces.Count -or !$world.Count -or $world[0].at_chest -ne $false -or $world[0].chest_opened -ne $false -or
        $moves -ne $wantMove -or $opens -ne $wantOpen -or $players -or $steps.Count -ne ($moves+$opens) -or
        $world[-1].at_chest -ne [bool]$moves -or $world[-1].chest_opened -ne [bool]$opens -or
        $chat.Count -ne $steps.Count -or @($chat -notmatch '^\[AI Companion -> player_only\] ').Count -or
        ($moves -and $surfaces[-1].status -eq $surfaces[0].status) -or ($opens -and $surfaces[-1].status -notmatch '550')){throw 'unexpected actual controls/world/actions'}
    $hub.Kill();$hub.WaitForExit()
    $scene=(Get-FileHash "$game/scripts/main_scene.gd").Hash
    if($scene -ne (Get-FileHash "$Release/GodotDemo/scripts/main_scene.gd").Hash){throw 'scene modified'}
    $row=[ordered]@{case=$DaemonCase;entry='mot-companiond start';verdict='pass';termination=$reason;steps=$steps;binding_denials=$bindingChecks;replay_denials=$replays;surfaces=$surfaces;
        initial=$world[0];final=$world[-1];move_actions=$moves;open_actions=$opens;player_actions=$players;model_calls=0;
        rust_exit=$p.ExitCode;godot_exit=$origin.ExitCode;owned_hub_cleanup_exit=$hub.ExitCode;
        rust_sha256=(Get-FileHash $exe).Hash;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;scene_sha256=$scene}
    [IO.File]::WriteAllText("$work/receipt.json",($row|ConvertTo-Json -Depth 8),$utf8)
}
