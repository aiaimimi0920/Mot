param([switch]$PaceUI,[switch]$ChestHintRegression,[switch]$ProfilePair,[switch]$Teammate,[switch]$ChatPreDelivery,[switch]$ChatAckLoss,[switch]$AgentCrash,[Parameter(Mandatory)][string]$Release,[Parameter(Mandatory)][string]$Godot,[switch]$ExplicitLoopback,[switch]$SessionSwitch,[switch]$Sokoban,[switch]$CompleteLevel,[switch]$PlayerDetour,[switch]$AdviceLimits,[switch]$LocalCandidate,[switch]$ControlRecovery,[switch]$EpochMemory,[switch]$WorkshopDebug,[ValidateSet('warm','quiet','denied')][string]$VoiceTrial,[switch]$LossRejoin,[switch]$ReviewedLearning,[switch]$ResidentRecovery,[switch]$LedgerCrash,[switch]$PlayerHint,[switch]$SceneRecall,[switch]$UnifiedCandidate,[switch]$HealthyPair,[switch]$NextStep,[string]$PlayerKit,[switch]$Presence,[switch]$SessionOrder)
$TenRounds=$PaceUI -and $env:MOT_TEST_PACE_PROFILE -cin 'ten-local','arch-local','recipe-local','exchange-local'
$ErrorActionPreference = 'Stop'
if ($PaceUI -and (!$HealthyPair -or @($PSBoundParameters.Keys|Where-Object {$_ -notin 'Release','Godot','ExplicitLoopback','HealthyPair','PaceUI'}).Count)){throw 'PaceUI requires the isolated healthy pair alone'}
. "$PSScriptRoot/live_pace_ui.ps1"
$follow=$PaceUI -and $env:MOT_TEST_PACE_PROFILE -like 'follow-*'
if ($follow) {
    $suite=[IO.File]::ReadAllText("$PSScriptRoot/follow_cases.json") | ConvertFrom-Json -AsHashtable
    $followCase=$env:MOT_TEST_PACE_PROFILE.Substring(7)
    $followBuild=if ($null -eq $env:MOT_TEST_FOLLOW_BUILD) {'current'} else {$env:MOT_TEST_FOLLOW_BUILD}
    $stallControl=$followCase -cin 'pair-stuck','pair-edge'
    $general=$followCase -cin ($suite.dev + $suite.holdout + $suite.bounds)
    $lampControl=$followCase -ceq 'multi-lamp'
    if ($env:MOT_TEST_PACE_PROFILE -cnotlike 'follow-*' -or
        (!$stallControl -and !$general -and !$lampControl -and $followCase -cnotin $suite.cases) -or
        ($followBuild -cne 'current' -and $followBuild -cnotin $suite.history.Keys)) {throw 'unknown follow case or build'}
}
. "$PSScriptRoot/live_exchange.ps1"
$exchangeEntry=if($PaceUI -and $env:MOT_TEST_PACE_PROFILE -ceq 'exchange-local' -and $env:MOT_TEST_EXCHANGE_ENTRY -cin 'check','play'){$env:MOT_TEST_EXCHANGE_ENTRY}else{''}
if ($NextStep -and !$HealthyPair){throw 'NextStep requires HealthyPair'}
if ($PlayerKit -and !$NextStep){throw 'PlayerKit requires NextStep'}
if ($Presence -and (!$HealthyPair -or $NextStep)){throw 'Presence requires HealthyPair alone'}
if ($SessionOrder -and !$Presence){throw 'SessionOrder requires Presence'}
if ($AgentCrash -and (!$HealthyPair -or $NextStep -or $Presence)){throw 'AgentCrash requires HealthyPair alone'}
if ($ChatAckLoss -and !$AgentCrash){throw 'ChatAckLoss requires AgentCrash'}
if ($ChatPreDelivery -and (!$AgentCrash -or $ChatAckLoss)){throw 'ChatPreDelivery requires isolated AgentCrash harness without ChatAckLoss'}
if ($ChestHintRegression -and (!$Teammate -or $ProfilePair)){throw 'ChestHintRegression requires Teammate alone'}
if ($ProfilePair -and !$Teammate){throw 'ProfilePair requires Teammate'}
if ($Teammate -and (!$HealthyPair -or @($PSBoundParameters.Keys | Where-Object {$_ -notin 'Release','Godot','ExplicitLoopback','HealthyPair','Teammate','ProfilePair','ChestHintRegression'}).Count)){throw 'Teammate requires HealthyPair alone'}
if ($HealthyPair -and (!$ExplicitLoopback -or @($PSBoundParameters.Keys | Where-Object {$_ -notin 'Release','Godot','ExplicitLoopback','HealthyPair','NextStep','PlayerKit','Presence','PaceUI','SessionOrder','AgentCrash','ChatAckLoss','ChatPreDelivery','Teammate','ProfilePair','ChestHintRegression'}).Count)){throw 'HealthyPair requires only the explicit loopback fixture'}
. "$PSScriptRoot/live_profile_pair.ps1"
. "$PSScriptRoot/live_teammate.ps1"
. "$PSScriptRoot/chat_pre_delivery.ps1"
. "$PSScriptRoot/live_agent_crash.ps1"
. "$PSScriptRoot/live_presence.ps1"
. "$PSScriptRoot/live_next_step.ps1"
. "$PSScriptRoot/live_healthy_pair.ps1"
if ($UnifiedCandidate -and (!$ExplicitLoopback -or !($PlayerHint -or $SceneRecall -or $ResidentRecovery -or $LedgerCrash))){throw 'UnifiedCandidate requires an isolated Field Trials acceptance mode'}
if ($SessionSwitch -and !$ExplicitLoopback){throw 'SessionSwitch requires the isolated explicit loopback fixture'}
. "$PSScriptRoot/live_sessions.ps1"
if ($LossRejoin -and (!$ExplicitLoopback -or $Sokoban -or $SessionSwitch)){throw 'LossRejoin requires isolated Field Trials alone'}
. "$PSScriptRoot/live_loss_rejoin.ps1"
if ($ReviewedLearning -and !$LossRejoin){throw 'ReviewedLearning requires LossRejoin'}
if ($SceneRecall -and !$ReviewedLearning){throw 'SceneRecall requires ReviewedLearning'}
. "$PSScriptRoot/live_review.ps1"
if ($ResidentRecovery -and (!$ExplicitLoopback -or $Sokoban -or $LossRejoin -or $SessionSwitch)){throw 'ResidentRecovery requires isolated Field Trials alone'}
. "$PSScriptRoot/live_resident.ps1"
if ($LedgerCrash -and (!$ExplicitLoopback -or $Sokoban -or $LossRejoin -or $SessionSwitch -or $ResidentRecovery)){throw 'LedgerCrash requires isolated Field Trials alone'}
. "$PSScriptRoot/live_ledger_crash.ps1"
if ($PlayerHint -and (!$ExplicitLoopback -or $Sokoban -or $SessionSwitch -or $LossRejoin -or $LedgerCrash -or $ResidentRecovery)){throw 'PlayerHint requires isolated Field Trials alone'}
. "$PSScriptRoot/live_player_hint.ps1"
. "$PSScriptRoot/live_sokoban.ps1"
if ($CompleteLevel -and !$Sokoban){throw 'CompleteLevel requires -Sokoban'}
. "$PSScriptRoot/live_sokoban_win.ps1"
if ($PlayerDetour -and (!$Sokoban -or $CompleteLevel)){throw 'PlayerDetour requires -Sokoban without -CompleteLevel'}
. "$PSScriptRoot/live_sokoban_detour.ps1"
if ($AdviceLimits -and (!$Sokoban -or $PlayerDetour -or $CompleteLevel)){throw 'AdviceLimits requires -Sokoban alone'}
. "$PSScriptRoot/live_sokoban_limits.ps1"
if ($LocalCandidate -and (!$Sokoban -or $PlayerDetour -or $CompleteLevel -or $AdviceLimits)){throw 'LocalCandidate requires -Sokoban alone'}
. "$PSScriptRoot/live_candidate.ps1"
if ($ControlRecovery -and !$LocalCandidate){throw 'ControlRecovery requires -LocalCandidate'}
. "$PSScriptRoot/live_control_recovery.ps1"
if ($EpochMemory -and (!$LocalCandidate -or $ControlRecovery)){throw 'EpochMemory requires -LocalCandidate without -ControlRecovery'}
if ($WorkshopDebug -and !$EpochMemory){throw 'WorkshopDebug requires -EpochMemory'}
. "$PSScriptRoot/live_epoch_memory.ps1"
. "$PSScriptRoot/live_voice.ps1"
if ($VoiceTrial -and (!$CompleteLevel -or !$Sokoban -or !$ExplicitLoopback)){throw 'VoiceTrial requires isolated Sokoban CompleteLevel'}
$slot=if ($Sokoban){'slot-sokoban'}else{'slot-field-trials'}
if ($Sokoban -and (!$ExplicitLoopback -or $SessionSwitch)){throw 'Use -Sokoban -ExplicitLoopback without -SessionSwitch'}
$crate = (Resolve-Path "$PSScriptRoot/..").Path
$binRoot=if ($PlayerKit){(Resolve-Path -LiteralPath $PlayerKit).Path}else{$crate}
$root = (Resolve-Path "$crate/../..").Path
$work = "$crate/target/live-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory -Path $work
$runtime = "$work/hub.runtime.json"
$game = "$work/game"
$utf8 = [Text.UTF8Encoding]::new($false)
$owned = [Collections.Generic.List[Diagnostics.Process]]::new()
$captures = [Collections.Generic.List[object]]::new()
# Some Windows PowerShell hosts inherit both Path and PATH, which breaks
# ProcessStartInfo.EnvironmentVariables. Normalize only this script process.
if (@([Environment]::GetEnvironmentVariables().Keys | Where-Object {$_ -ieq 'Path'}).Count -gt 1){
    $savedPath=$env:Path
    [Environment]::SetEnvironmentVariable('PATH',$null)
    [Environment]::SetEnvironmentVariable('Path',$null)
    [Environment]::SetEnvironmentVariable('Path',$savedPath)
}
function Capture($stream,$name) {
    $file=[IO.File]::Open("$work/$name",[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
    $captures.Add(@{file=$file;copy=$stream.BaseStream.CopyToAsync($file)})
}
function Launch($exe,$arguments,$extra=@{},$captureGodot='',$cwd=$work) {
    $p = [Diagnostics.ProcessStartInfo]::new()
    $p.FileName = (Resolve-Path $exe).Path
    $p.Arguments = $arguments
    $p.WorkingDirectory = $cwd
    $p.UseShellExecute = $false
    $p.CreateNoWindow = $true
    $p.WindowStyle = 'Hidden'
    $p.RedirectStandardOutput = $true
    $p.RedirectStandardError = [bool]$captureGodot
    $p.RedirectStandardInput = $true
    $p.EnvironmentVariables.Clear()
    foreach ($k in 'SystemRoot','WINDIR','PATH','COMSPEC') { $p.EnvironmentVariables[$k]=[Environment]::GetEnvironmentVariable($k) }
    foreach ($k in 'TEMP','TMP','APPDATA','LOCALAPPDATA','USERPROFILE','HOME') { $p.EnvironmentVariables[$k]=$work }
    $p.EnvironmentVariables['G2A_HUB_RUNTIME_FILE']=$runtime
    foreach ($k in $extra.Keys) { $p.EnvironmentVariables[$k]=$extra[$k] }
    $proc=[Diagnostics.Process]::Start($p)
    $owned.Add($proc)
    if ($captureGodot) {
        Capture $proc.StandardOutput "$captureGodot.stdout.log"
        Capture $proc.StandardError "$captureGodot.stderr.log"
    }
    $proc
}
function Wait-Until($check,$label) {
    $until=[datetime]::UtcNow.AddSeconds(24)
    do { if (& $check) { return }; Start-Sleep -Milliseconds 75 } while ([datetime]::UtcNow -lt $until)
    throw "timeout: $label"
}
function Send-Control($obj) {
    $client=[Net.Sockets.TcpClient]::new('127.0.0.1',$port)
    $stream=$client.GetStream()
    $obj.token=$token
    $bytes=$utf8.GetBytes(($obj|ConvertTo-Json -Compress)+"`n")
    $stream.Write($bytes,0,$bytes.Length)
    $reader=[IO.StreamReader]::new($stream,$utf8)
    @{client=$client;reader=$reader;task=$reader.ReadLineAsync()}
}
function Receive-Control($call) {
    try {
        if (!$call.task.Wait(38000)) {throw 'control timeout'}
        $r=$call.task.Result | ConvertFrom-Json
        if (!$r.ok) {throw "control: $($r.error)"}
        $r.result
    } finally {$call.client.Dispose()}
}
function Pending($kind) { (Invoke-RestMethod "$dashboard/trusted/pending" -Headers $headers -TimeoutSec 3).$kind }
function Decide($path,$payload) {
    $r=Invoke-RestMethod "$dashboard/trusted/$path" -Method Post -Headers $headers -ContentType application/json -Body ($payload|ConvertTo-Json -Compress)
    if (!$r.ok) {throw 'test player decision rejected'}
}
try {
    if ($Sokoban){
        Stage-Sokoban
    }else{
    Copy-Item "$root/games/field_trials" $game -Recurse
    Copy-Item "$Release/GodotDemo/addons" "$game/addons" -Recurse
    $null=New-Item -ItemType Directory "$game/online"
    foreach ($f in 'demo_game_connection.gd','demo_lifecycle.gd') {Copy-Item "$Release/GodotDemo/scripts/$f" "$game/online/$f"}
    # Test-only observer on the existing game chat signal. Never log message text.
    $bridge=[IO.File]::ReadAllText("$root/scripts/field_trials/bridge.gd")
    if ($PaceUI){
        Copy-Item "$crate/godot/chest_panel/control.gd" "$game/online/panel_control.gd"
        Copy-Item "$crate/godot/field_pace/panel.gd" "$game/online/pace_panel.gd"
        Copy-Item "$PSScriptRoot/pace_player.gd" "$game/online"
        Copy-Item "$PSScriptRoot/risk_card.gd" "$game/online"
        $bridge=$bridge.Replace('add_child(connection)',"add_child(connection)`n`tpreload(`"pace_panel.gd`").new().attach(self)`n`tpreload(`"pace_player.gd`").new().attach(self)")
        if ($stallControl) {
            Copy-Item "$PSScriptRoot/pace_stall.gd" "$game/online"
            $bridge=$bridge.Replace('preload("pace_player.gd")','preload("pace_stall.gd")')
        } elseif ($general) {
            $cards=if ($followCase -cin $suite.bounds) {'pace_bounds.gd'} else {'pace_general.gd'}
            Copy-Item "$PSScriptRoot/$cards" "$game/online"
            $bridge=$bridge.Replace('preload("pace_player.gd")',('preload("' + $cards + '")'))
        } elseif ($lampControl) {
            Copy-Item "$PSScriptRoot/pace_lamp.gd" "$game/online"
            $bridge=$bridge.Replace('preload("pace_player.gd")','preload("pace_lamp.gd")')
        }
    }
    if ($PlayerHint -or $SceneRecall -or $HealthyPair){
        $playerScript=if ($follow) {'follow_player.gd'} else {'hint_player.gd'}
        Copy-Item "$PSScriptRoot/$playerScript" "$game/online/hint_player.gd"
        $bridge=$bridge.Replace('add_child(connection)',"add_child(connection)`n`tpreload(`"hint_player.gd`").new().attach(self)")
    }
    Copy-Item "$PSScriptRoot/registration_probe.gd" "$game/online/registration_probe.gd"
    if ($ExplicitLoopback){
        Copy-Item "$PSScriptRoot/explicit_host.gd" "$game/online/explicit_host.gd"
        Copy-Item "$PSScriptRoot/select_test_runtime.gd" "$game/online/select_test_runtime.gd"
        $bridge=$bridge.Replace('preload("demo_game_connection.gd")','preload("explicit_host.gd")')
    }
    $bridge=$bridge.Replace('add_child(connection)',"add_child(connection)`n`tpreload(`"registration_probe.gd`").attach(connection)`n`tconnection.message.connect(func(t):`n`t`tif t.begins_with(`"[Agent] `"): print(`"TRIAL_CHAT_PRESENT`"))")
    [IO.File]::WriteAllText("$game/online/bridge.gd",$bridge,$utf8)
    }
    $editor=Launch $Godot "--headless --path `"$game`" --editor --import --log-file `"$work/import.log`"" @{} 'editor'
    if (!$editor.WaitForExit(90000) -or $editor.ExitCode -ne 0) {throw 'Godot import failed'}
    $originEnv=@{}
    $dashboardAuth=@{}
    if ($ExplicitLoopback){
        # The packaged game hashes the runtime path to a fixed lock port. A fresh
        # GUID can land in a Windows excluded range. Choose the fixture namespace
        # before its Hub exists; the actual game must still acquire the same lock.
        $probe=Launch $Godot "--headless --path `"$game`" --log-file `"$work/ports.log`" --script res://online/select_test_runtime.gd" @{MOT_TEST_SLOT=$slot} 'ports'
        if (!$probe.WaitForExit(10000) -or $probe.ExitCode -ne 0){throw 'Godot lock-port preflight failed; see ports.log'}
        $selected=@([IO.File]::ReadAllLines("$work/ports.log")|Where-Object {$_ -match '^TRIAL_RUNTIME_INDEX \d+$'})
        if ($selected.Count -ne 1 -or $selected[0] -notmatch '^TRIAL_RUNTIME_INDEX ([0-9]|1[0-5])$'){throw 'Invalid preflight index'}
        $index=[int]$Matches[1]
        if ($index -ne 0){$runtime="$runtime.$index"}
        # Synthetic one-run values via the Hub's native CLI; no real account/keys.
        $ot=[guid]::NewGuid().ToString('N');$ct=[guid]::NewGuid().ToString('N');$pt=[guid]::NewGuid().ToString('N')
        $ledgerArg=''
        if ($LedgerCrash){
            $ledger=[IO.Path]::GetFullPath("$work/hub-ledger.json")
            if (Test-Path -LiteralPath $ledger){throw 'ledger must start fresh'}
            $ledgerArg="--ledger `"$ledger`""
        }
        $hubBinary=if ($HealthyPair){"$binRoot/target/grant-check/intelligent-hub.exe"}else{"$Release/Hub/intelligent-hub.exe"}
        if ($AgentCrash){$hubBinary=New-StoppableFixtureHub}
        $desktopArgs=if (!$HealthyPair){'-desktop=false -stdin-control'}else{'-open-dashboard=false'}
        $hub=Launch $hubBinary "$desktopArgs -origin-addr 127.0.0.1:0 -core-addr 127.0.0.1:0 -consent-addr 127.0.0.1:0 $ledgerArg -no-runtime-file -print-ports-json -origin-token $ot -core-tokens $ct=fixture-core -consent-token $pt"
        $ports=$hub.StandardOutput.ReadLineAsync()
        if (!$ports.Wait(6000) -or !$ports.Result){throw 'no Hub port inventory'}
        $manifest=$ports.Result|ConvertFrom-Json
        if ($manifest.origin_addr -notmatch '^127\.0\.0\.1:(\d+)$'){throw 'unexpected Origin endpoint'}
        $originEnv=@{MOT_TEST_ORIGIN_TOKEN=$ot;MOT_TEST_ORIGIN_PORT=$Matches[1]}
        $pair=@{core_url=$manifest.core_url;core_token=$ct}
        $dashboardAuth=@{Authorization="Bearer $pt"}
    }else{
        $hub=Launch "$Release/Hub/intelligent-hub.exe" "-desktop -runtime-file `"$runtime`" -open-dashboard=false -stdin-control"
        $hub.BeginOutputReadLine()
        Wait-Until {if ($hub.HasExited){throw "Hub exited $($hub.ExitCode) before pairing"};Test-Path "$runtime.pairing.json"} 'Hub pairing'
        $manifest=[IO.File]::ReadAllText($runtime)|ConvertFrom-Json
        $pair=[IO.File]::ReadAllText("$runtime.pairing.json")|ConvertFrom-Json
        if ($manifest.pid -ne $hub.Id -or $pair.pid -ne $hub.Id -or $pair.core_url -ne $manifest.core_url) {throw 'Hub identity mismatch'}
    }
    $dashboard=$manifest.dashboard_url.TrimEnd('/')
    if (([uri]$dashboard).Host -ne '127.0.0.1' -or ([uri]$pair.core_url).Host -ne '127.0.0.1') {throw 'not loopback'}
    $html=(Invoke-WebRequest "$dashboard/" -UseBasicParsing -Headers $dashboardAuth).Content
    if ($html -notmatch 'const CSRF = "([a-f0-9]{32})"') {throw 'no player control'}
    $headers=@{'X-G2A-CSRF'=$Matches[1]}
    foreach ($name in 'registration.ready','registration.failed','stop.fixture'){
        if (Test-Path -LiteralPath "$game/$name"){throw "not a fresh game fixture: $name"}
    }
    $clock=[Diagnostics.Stopwatch]::StartNew()
    if($PaceUI){Set-PaceRound 0}
    if ($VoiceTrial){$originEnv.MOT_TEST_VOICE='1'}
    if ($AdviceLimits){$originEnv.G2A_SOKOBAN_LEVEL='2'}
    $trial=if ($Teammate){$originEnv.MOT_TEST_TEAMMATE='1';' --trial=09-09'}elseif ($PlayerHint -or $NextStep){' --trial=08-09'}else{''}
    $display='--headless'
    if($exchangeEntry){$trial=' --trial=10-06';if($exchangeEntry -ceq 'play'){$display=''}}
    $origin=Launch $Godot "$display --path `"$game`" --log-file `"$work/game.log`" -- --hub$trial" $originEnv 'game'
    while ($true) {
        if ($origin.HasExited){throw "Godot exited before registration (exit $($origin.ExitCode)); see game.stderr.log"}
        if (Test-Path -LiteralPath "$game/registration.failed"){throw 'Godot rejected registration; see game.stdout.log and game.stderr.log'}
        if (Test-Path -LiteralPath "$game/registration.ready"){break}
        if ($clock.ElapsedMilliseconds -ge 20000){throw 'Godot alive, registration timed out; see game.stdout.log and game.stderr.log'}
        Start-Sleep -Milliseconds 50
    }
    $registrationMs=$clock.ElapsedMilliseconds
    if($exchangeEntry){
        $evidence=Test-ExchangeEntry
    }elseif ($PaceUI){
        $evidence=Test-PaceUI
    }elseif ($ProfilePair){
        $evidence=Test-ProfilePair
    }elseif ($Teammate){
        $evidence=Test-Teammate
    }elseif ($ChatPreDelivery){
        $evidence=Test-ChatPreDelivery
    }elseif ($AgentCrash){
        $evidence=Test-AgentCrash
    }elseif ($Presence){
        $evidence=Test-Presence
    }elseif ($NextStep){
        $evidence=Test-NextStep
    }elseif ($HealthyPair){
        $evidence=Test-HealthyPair
    }elseif ($PlayerHint){
        $evidence=Test-PlayerHint
    }elseif ($LedgerCrash){
        $evidence=Test-LedgerCrash
    }elseif ($ResidentRecovery){
        $evidence=Test-ResidentRecovery
    }elseif ($LossRejoin){
        $evidence=Test-LossRejoin
    }elseif ($VoiceTrial){
        $evidence=Test-VoiceTrial
    }elseif ($EpochMemory){
        $evidence=Test-EpochMemory
    }elseif ($LocalCandidate){
        $evidence=Test-LocalCandidate
    }else{
    Start-TestAgent
    $firstPrompt=Open-TestSession
    $view=View-TestFrame
    if ($Sokoban){
        $evidence=if ($CompleteLevel){Test-SokobanWin $view $firstPrompt}elseif ($PlayerDetour){Test-SokobanDetour $view $firstPrompt}elseif ($AdviceLimits){Test-SokobanLimits $view $firstPrompt}else{Test-Sokoban $view $firstPrompt}
    }else{
    if (!$view.suggestion.ticket -or !$view.chat_delivered) {throw 'no suggestion or chat receipt'}
    $action=Confirm-TestSuggestion $view.suggestion.ticket
    $receipt=$action.receipt
    $hubPrompt=$action.prompt
    $switchEvidence=if ($SessionSwitch){Test-SessionSwitch $view $action $firstPrompt}
    $null=Receive-Control (Send-Control @{op='close'})
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $gameLines=[IO.File]::ReadAllLines("$work/game.log")
    if ($gameLines -notcontains 'TRIAL_CHAT_PRESENT'){throw 'game chat delivery missing'}
    $effects=@($gameLines|Where-Object {$_.StartsWith('TRIAL_EFFECT ')} )
    $expectedEffects=if ($SessionSwitch){2}else{1}
    if ($effects.Count -ne $expectedEffects){throw "expected $expectedEffects game effects"}
    $effect=$effects[0].Substring(13)|ConvertFrom-Json
    if (!$effect.execution_id -or $effect.world.turn -ne $view.turn+1){throw 'game turn did not advance'}
    if ($SessionSwitch){
        $last=$effects[1].Substring(13)|ConvertFrom-Json
        if (!$last.execution_id -or $effect.execution_id -eq $last.execution_id -or $last.world.turn -ne $switchEvidence.second_turn -or $last.world.status -ne $switchEvidence.terminal_status){throw 'second Godot effect mismatch'}
        if ($gameLines -contains 'TRIAL_CHAT_WRONG_AUDIENCE'){throw 'chat escaped player-only scope'}
        $chatCount=@($gameLines|Where-Object {$_ -eq 'TRIAL_CHAT_PLAYER_ONLY'}).Count
        if ($chatCount -ne 3){throw "expected two welcomes and one quiet outcome; game received $chatCount messages"}
        $quietLines=@($gameLines|Where-Object {$_.StartsWith('TRIAL_QUIET ')})
        if ($quietLines.Count -ne 1 -or $quietLines[0] -ne "TRIAL_QUIET $($switchEvidence.terminal_reason) $($switchEvidence.second_turn)"){throw 'missing or repeated game-side quiet acknowledgement'}
        $switchEvidence.terminal_once=$true
        $switchEvidence.game_player_only_messages=$chatCount
        $switchEvidence.second_execution_id=$last.execution_id
    }
    }
    }
    if ($HealthyPair -and !$AgentCrash){
        # The source CLI has no stdin stop on Windows. Only release this owned
        # child after both clients have already shut down. No Hub restart.
        if (!$owned.Contains($hub) -or $hub.HasExited -or !$agent.HasExited -or !$origin.HasExited){throw 'unexpected pair teardown state'}
        $hub.Kill()
        if (!$hub.WaitForExit(6000)){throw 'test Hub cleanup timeout'}
        $evidence.hub_cleanup='owned process terminated after clients exited'
    }else{
    if ($AgentCrash){$hub.StandardInput.Close()}else{
    $stop=[Text.Encoding]::ASCII.GetBytes("`nstop`n")
    $hub.StandardInput.BaseStream.Write($stop,0,$stop.Length);$hub.StandardInput.BaseStream.Flush()
    }
    if (!$hub.WaitForExit(12000)){throw 'Hub stop timeout'}
    if ($hub.ExitCode -ne 0 -or (Test-Path "$runtime.pairing.json")){throw "Hub cleanup failed (exit $($hub.ExitCode))"}
    }
    if ($ControlRecovery -or $EpochMemory -or $VoiceTrial -or $LossRejoin -or $ResidentRecovery -or $LedgerCrash -or $PlayerHint){$evidence.fixture_hub_exit=$hub.ExitCode}
    if ($HealthyPair){$evidence.fixture_hub_exit=$hub.ExitCode}
    if (!$Sokoban -and !$LossRejoin -and !$ResidentRecovery -and !$LedgerCrash -and !$PlayerHint -and !$HealthyPair){
    if (!$SessionSwitch -and (Test-Path "$work/memory.sqlite")){throw 'unexpected memory persistence'}
    if ($ExplicitLoopback -and !$hubPrompt){throw 'fixture expected real Hub confirmation'}
    $evidence=[ordered]@{source='headless-live';explicit_loopback=[bool]$ExplicitLoopback;registration_ms=$registrationMs;turn_before=$view.turn;turn_after=$effect.world.turn;epoch=$view.epoch;rev=$view.rev;choice=$view.suggestion.choice;receipt=$receipt;execution_id=$effect.execution_id;hub_prompt=$hubPrompt;chat_reason=$view.companion.reason;game_chat_seen=$true;memory_created=(Test-Path "$work/memory.sqlite")}
    if ($SessionSwitch){$evidence.session_switch=$switchEvidence}
    }
    $evidence=$evidence|ConvertTo-Json -Depth 6
    [IO.File]::WriteAllText("$work/receipt.json",$evidence,$utf8)
    Write-Host $evidence
    if ($AgentCrash -and ($evidence|ConvertFrom-Json).replayed){throw 'duplicated terminal accompaniment'}
    if ($LedgerCrash -and ($evidence|ConvertFrom-Json).verdict -ne 'pass'){throw 'frozen behavior mismatch; see receipt.json'}
} finally {
    if ($AgentCrash){
        if ($agent -and !$agent.HasExited){$null=Stop-EpochCandidate}
        if ($origin -and !$origin.HasExited){[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8);if (!$origin.WaitForExit(10000)){throw 'game cleanup timeout'}}
        if ($hub -and !$hub.HasExited){$hub.StandardInput.Close();if (!$hub.WaitForExit(10000)){throw 'Hub cleanup timeout'}}
    }else{
        foreach ($p in $owned){if (!$p.HasExited){if ($p -eq $hub){$p.StandardInput.WriteLine('stop');$p.StandardInput.Flush();$null=$p.WaitForExit(5000)};if (!$p.HasExited){$p.Kill();$p.WaitForExit()}}}
    }
    foreach ($cap in $captures){try{$cap.copy.GetAwaiter().GetResult() | Out-Null}finally{$cap.file.Dispose()}}
    foreach ($p in $owned){$p.Dispose()}
    Write-Host "Evidence: $work"
}
