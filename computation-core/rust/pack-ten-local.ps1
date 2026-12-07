# Local synthetic acceptance kit. No runtime manifests, databases or run logs.
param([ValidateSet('ten-local','exchange-local')][string]$Profile='ten-local')
$ErrorActionPreference='Stop'
$crate=$PSScriptRoot
$root=(Resolve-Path "$crate/../..").Path
$kit=(New-Item -ItemType Directory "$crate/target/ten-kit-$([guid]::NewGuid().ToString('N'))").FullName
$out="$kit/computation-core/rust"
function Stage($from,$to){
    $null=[IO.Directory]::CreateDirectory((Split-Path -Parent $to))
    Copy-Item -LiteralPath $from -Destination $to -Recurse
}
Stage "$crate/target/$Profile/mot-companiond.exe" "$out/target/$Profile/mot-companiond.exe"
Stage "$crate/target/grant-check/intelligent-hub.exe" "$out/target/grant-check/intelligent-hub.exe"
foreach($name in 'field_pace','chest_panel'){Stage "$crate/godot/$name" "$out/godot/$name"}
Stage "$root/games/field_trials" "$kit/games/field_trials"
Stage "$root/scripts/field_trials/bridge.gd" "$kit/scripts/field_trials/bridge.gd"
# Resolve the literal dot-source imports of these two script entries only.
$todo=[Collections.Generic.Queue[string]]::new()
foreach($n in 'live.ps1','live_chest_preflight.ps1'){$todo.Enqueue($n)}
while($todo.Count){
    $n=$todo.Dequeue()
    if(Test-Path -LiteralPath "$out/tests/$n"){continue}
    Stage "$crate/tests/$n" "$out/tests/$n"
    foreach($m in [regex]::Matches([IO.File]::ReadAllText("$crate/tests/$n"),'(?m)^\s*\. "\$PSScriptRoot/([a-z_]+\.ps1)"')){
        $todo.Enqueue($m.Groups[1].Value)
    }
}
foreach($n in 'pace_text.json','chest_panel_text.json','pace_player.gd','hint_player.gd','chest_observer.gd','chest_clicker.gd','explicit_host.gd','registration_probe.gd','select_test_runtime.gd'){
    Stage "$crate/tests/$n" "$out/tests/$n"
}
Stage "$crate/ten-run.ps1" "$kit/run.ps1"
[IO.File]::WriteAllText("$kit/profile.txt",$Profile,[Text.UTF8Encoding]::new($false))
$files=@(Get-ChildItem -LiteralPath $kit -File -Recurse|ForEach-Object {
    [ordered]@{file=$_.FullName.Substring($kit.Length+1);sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}
})
[IO.File]::WriteAllText("$kit/files.json",($files|ConvertTo-Json),[Text.UTF8Encoding]::new($false))
Write-Output $kit
