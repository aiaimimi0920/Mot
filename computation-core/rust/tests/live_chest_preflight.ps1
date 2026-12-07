param(
    [switch]$Architecture,
    [ValidateSet('arch-local','recipe-local','exchange-local')][string]$ArchitectureProfile='arch-local',
    [switch]$TenRounds,
    [switch]$PaceChestRegression,
    [ValidateSet('success','decline','revoke','cancel','expired','disconnect','manual')][string]$PanelCase,
    [ValidateSet('success','decline_open','revoke','expired','changed','cancel')][string]$DaemonCase,
    [ValidateSet('success','unconfirmed','decline_open','revoke','expired','changed')][string]$PartnerCase,
    [string]$Release='C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4',
    [string]$Godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe'
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/chest_origin_worker.ps1"
if($PSBoundParameters.ContainsKey('ArchitectureProfile') -and !$Architecture){throw 'ArchitectureProfile requires Architecture'}
if($Architecture -and (!$TenRounds -or !$PanelCase)){throw 'Architecture needs the isolated TenRounds panel fixture'}
if ($PaceChestRegression -and !$DaemonCase){throw 'PaceChestRegression requires DaemonCase'}
if (($DaemonCase -and $PartnerCase) -or ($PanelCase -and ($DaemonCase -or $PartnerCase))){throw 'choose one candidate'}
$crate=(Resolve-Path "$PSScriptRoot/..").Path
$work=(New-Item -ItemType Directory "$crate/target/chest-$([guid]::NewGuid().ToString('N'))").FullName
$game=(New-Item -ItemType Directory "$work/game").FullName
$utf8=[Text.UTF8Encoding]::new($false)
$owned=@();$runtime="$work/runtime.json";$rows=@()
function Child($exe,$arguments,$extra=@{}){
    $s=[Diagnostics.ProcessStartInfo]::new((Resolve-Path $exe).Path,$arguments)
    $s.UseShellExecute=$false;$s.CreateNoWindow=$true;$s.WorkingDirectory=$work
    $s.RedirectStandardOutput=$true;$s.RedirectStandardError=$true
    $s.RedirectStandardInput=$true
    $s.StandardOutputEncoding=$utf8
    $s.EnvironmentVariables.Clear()
    foreach($k in 'SystemRoot','WINDIR','Path','COMSPEC'){$s.EnvironmentVariables[$k]=[Environment]::GetEnvironmentVariable($k)}
    foreach($k in 'USERPROFILE','HOME','TEMP','TMP','APPDATA','LOCALAPPDATA'){$s.EnvironmentVariables[$k]=$work}
    $s.EnvironmentVariables['G2A_HUB_RUNTIME_FILE']=$runtime
    foreach($k in $extra.Keys){$s.EnvironmentVariables[$k]=$extra[$k]}
    $p=[Diagnostics.Process]::Start($s);$script:owned+=@($p);$p
}
function Until($test,$label){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do {if (&$test){return};Start-Sleep -Milliseconds 80}while($clock.Elapsed.TotalSeconds -lt 24)
    throw "timeout: $label"
}
try{
    foreach ($n in 'project.godot','scripts','scenes','addons'){Copy-Item -LiteralPath "$Release/GodotDemo/$n" -Destination $game -Recurse}
    Set-ChestOriginWorker $game
    Copy-Item "$PSScriptRoot/chest_observer.gd" $game
    if ($DaemonCase){[IO.File]::WriteAllText("$game/observe-surface.fixture",'',$utf8)}
    [IO.File]::AppendAllText("$game/project.godot","`n[autoload]`nChestFixture=`"*res://chest_observer.gd`"`n",$utf8)
    if ($PanelCase){
        Copy-Item "$crate/godot/chest_panel" $game -Recurse
        [IO.File]::AppendAllText("$game/project.godot","ChestPanel=`"*res://chest_panel/panel.gd`"`n",$utf8)
        if ($PanelCase -ne 'manual'){
            Copy-Item "$PSScriptRoot/chest_clicker.gd" $game
            [IO.File]::AppendAllText("$game/project.godot","ChestClicker=`"*res://chest_clicker.gd`"`n",$utf8)
            [IO.File]::WriteAllText("$game/observe-surface.fixture",'',$utf8)
        }
    }
    $edit=Child $Godot "--headless --path `"$game`" --editor --import --log-file `"$work/import.log`""
    $edit.BeginOutputReadLine();$edit.BeginErrorReadLine()
    if (!$edit.WaitForExit(90000) -or $edit.ExitCode){throw 'import failed'}
    # Select a bindable synthetic namespace, never bypass the game's lease.
    $selector=[IO.File]::ReadAllText("$PSScriptRoot/select_test_runtime.gd").Replace('res://online/demo_lifecycle.gd','res://scripts/demo_lifecycle.gd')
    [IO.File]::WriteAllText("$game/select_test_runtime.gd",$selector,$utf8)
    $probe=Child $Godot "--headless --path `"$game`" --log-file `"$work/ports.log`" --script res://select_test_runtime.gd" @{MOT_TEST_SLOT='slot-godot-demo'}
    $probe.BeginOutputReadLine();$probe.BeginErrorReadLine()
    if (!$probe.WaitForExit(10000) -or $probe.ExitCode){throw 'no bindable fixture lease'}
    $indices=@([IO.File]::ReadAllLines("$work/ports.log") -match '^TRIAL_RUNTIME_INDEX ([0-9]|1[0-5])$')
    if ($indices.Count -ne 1){throw 'ambiguous lease probe'}
    $index=[int]($indices[0].Split(' ')[1])
    if ($index){$runtime="$runtime.$index"}
    $ot=[guid]::NewGuid().ToString('N');$ct=[guid]::NewGuid().ToString('N');$pt=[guid]::NewGuid().ToString('N')
    $hub=Child "$crate/target/grant-check/intelligent-hub.exe" "-open-dashboard=false -origin-addr 127.0.0.1:0 -core-addr 127.0.0.1:0 -consent-addr 127.0.0.1:0 -origin-token $ot -core-tokens $ct=fixture-core -consent-token $pt -runtime-file `"$runtime`" -print-ports-json"
    $hub.BeginErrorReadLine()
    $line=$hub.StandardOutput.ReadLineAsync()
    if (!$line.Wait(6000)){throw 'no Hub inventory'}
    $m=$line.Result|ConvertFrom-Json
    Until {Test-Path -LiteralPath $runtime} 'fixture manifest'
    $manifest=[IO.File]::ReadAllText($runtime)|ConvertFrom-Json
    if ($manifest.pid -ne $hub.Id -or ([uri]$manifest.origin_url).Authority -ne $m.origin_addr -or $manifest.core_url -ne $m.core_url){throw 'wrong manifest'}
    foreach($url in $manifest.origin_url,$m.core_url,$m.dashboard_url){if (([uri]$url).Host -ne '127.0.0.1'){throw 'not loopback'}}
    # Feed the unmodified game's native pairing validator the actual fixture PID,
    # address and token. No desktop user pairing files are read.
    [IO.File]::WriteAllText("$runtime.pairing.json",(@{g2a_version=$manifest.g2a_version;pid=$hub.Id;origin_url=$manifest.origin_url;origin_token=$ot}|ConvertTo-Json),$utf8)
    $ui=$m.dashboard_url.TrimEnd('/')
    $headers=@{Authorization="Bearer $pt"}
    if ((Invoke-WebRequest "$ui/" -UseBasicParsing -Headers $headers -TimeoutSec 4).Content -notmatch 'const CSRF = "([a-f0-9]{32})"'){throw 'no trusted player UI'}
    $headers['X-G2A-CSRF']=$Matches[1]
    $gameEnv=@{};$display='--headless'
    if($PanelCase){
        $gameEnv.MOT_CHEST_PANEL_TOKEN=[guid]::NewGuid().ToString('N')
        $gameEnv.MOT_CHEST_PANEL_PORT_FILE="$work/panel.port"
        if($PanelCase -eq 'manual'){$display='';$gameEnv.MOT_PANEL_MANUAL='1'}
    }
    $origin=Child $Godot "$display --path `"$game`" --log-file `"$work/game.log`"" $gameEnv
    $origin.BeginOutputReadLine();$origin.BeginErrorReadLine()
    Until {if($origin.HasExited){throw 'Godot exited'};Test-Path "$game/game.ready"} 'native game registration'
    if ($PanelCase){
        . "$PSScriptRoot/chest_steps.ps1"
        . "$PSScriptRoot/chest_service.ps1"
        . "$PSScriptRoot/chest_panel.ps1"
        Test-ChestPanel
        return
    }
    if ($DaemonCase){
        . "$PSScriptRoot/chest_steps.ps1"
        . "$PSScriptRoot/chest_service.ps1"
        Test-ChestService
        return
    }
    if ($PartnerCase){
        . "$PSScriptRoot/chest_steps.ps1"
        Test-ChestSteps
        return
    }
    $exe="$crate/target/teammate/examples/chest_preflight.exe"
    foreach($case in 'read_only','unconfirmed','player_requested'){
        if($case -eq 'player_requested'){
            [IO.File]::WriteAllText("$game/player.request",'',$utf8)
            Until {Test-Path "$game/command.ack"} 'real command button ACK'
        }
        $p=Child $exe '' @{CHEST_CASE=$case;MOT_CORE_ADDR=([uri]$m.core_url).Authority;MOT_CORE_TOKEN=$ct}
        $out=$p.StandardOutput.ReadToEndAsync();$err=$p.StandardError.ReadToEndAsync()
        Until {if($p.HasExited){throw "no fresh scope: $($err.Result)"}; (Invoke-RestMethod "$ui/trusted/pending" -Headers $headers -TimeoutSec 4).scope_prompts} 'scope'
        $prompts=@((Invoke-RestMethod "$ui/trusted/pending" -Headers $headers -TimeoutSec 4).scope_prompts)
        if ($prompts.Count -ne 1 -or !$prompts[0].prompt_id){throw 'ambiguous scope'}
        $decision=Invoke-RestMethod "$ui/trusted/decide-scope" -Method Post -Headers $headers -TimeoutSec 4 -ContentType application/json -Body (@{prompt_id=$prompts[0].prompt_id;approved=$true;remember_auto_join=$false}|ConvertTo-Json)
        if (!$decision.ok -or !$p.WaitForExit(12000) -or $p.ExitCode){throw "preflight failed: $($err.Result)"}
        $row=$out.Result|ConvertFrom-Json
        $row|Add-Member -NotePropertyName rust_exit -NotePropertyValue $p.ExitCode
        $rows+=$row
    }
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode){throw 'game shutdown failed'}
    $logs=[IO.File]::ReadAllLines("$work/game.log")
    $boards=@($logs -match '^G2A_DEMO_WORLD: ')
    if (!$boards.Count -or @($logs -match '\[Origin\] #0[1256] ').Count){throw 'unexpected game effect'}
    foreach($board in $boards){$w=$board.Substring(16)|ConvertFrom-Json;if ($w.chest_opened -ne $false -or $w.at_chest -ne $false){throw 'board changed'}}
    $hub.Kill();$hub.WaitForExit()
    $receipt=[ordered]@{verdict='blocked_requires_proximity';cases=$rows;ready_action_confirmations=0;execution_receipts=0;companion_actions=0;player_actions=0;model_calls=0;player_command_ack=$true;godot_exit=$origin.ExitCode;owned_hub_cleanup_exit=$hub.ExitCode;rust_sha256=(Get-FileHash $exe).Hash;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;main_scene_sha256=(Get-FileHash "$game/scripts/main_scene.gd").Hash}
    if ($receipt.main_scene_sha256 -ne (Get-FileHash "$Release/GodotDemo/scripts/main_scene.gd").Hash){throw 'game source changed'}
    [IO.File]::WriteAllText("$work/receipt.json",($receipt|ConvertTo-Json -Depth 6),$utf8)
} finally {
    foreach($p in $owned){if (!$p.HasExited){$p.Kill();$p.WaitForExit()};$p.Dispose()}
    if (Test-Path -LiteralPath "$runtime.pairing.json"){
        $file=(Resolve-Path -LiteralPath "$runtime.pairing.json").Path
        if ([IO.Path]::GetDirectoryName($file) -ne $work -or !$work.StartsWith("$crate\target\chest-")){throw 'unexpected pairing path'}
        Remove-Item -LiteralPath $file
    }
    Write-Host "Evidence: $work"
}
