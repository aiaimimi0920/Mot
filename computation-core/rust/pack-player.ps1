param([ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Name='local-player-kit')
$ErrorActionPreference='Stop'
$kit=Join-Path "$PSScriptRoot/target" $Name
$pins=@{
    'next-step/mot-ask.exe'='126D27446F8A7D18BD6D598AAA34469B6479D5B60E67E9AE98B12D516C186D3B'
    'next-step/mot-companiond.exe'='322E24A4B071E09044884FE9815943BEDDBD617F283EEB1A256B5EC455ABA98F'
    'grant-check/intelligent-hub.exe'='72FB779920E1BE0F278E82B8D6AFC20BFFECC49543ADB63D694FC8529EB8FB36'
}
foreach ($file in $pins.Keys){
    if ((Get-FileHash -LiteralPath "$PSScriptRoot/target/$file").Hash -ne $pins[$file]){throw "Candidate SHA mismatch: $file"}
}
# Preserve the player's existing launcher's relative path. Never merge directories.
$null=New-Item -ItemType Directory -Path $kit
foreach ($profile in 'next-step','grant-check'){$null=New-Item -ItemType Directory -Path "$kit/target/$profile"}
foreach ($file in $pins.Keys){
    Copy-Item -LiteralPath "$PSScriptRoot/target/$file" -Destination "$kit/target/$file"
    if ((Get-FileHash -LiteralPath "$kit/target/$file").Hash -ne $pins[$file]){throw "Incomplete copy: $file"}
}
$launcher=[IO.Directory]::GetFiles($PSScriptRoot,'*.cmd') | Where-Object {[IO.File]::ReadAllText($_).Contains('%~dp0target\next-step\mot-ask.exe')}
if (@($launcher).Count -ne 1){throw 'Expected one player launcher'}
Copy-Item -LiteralPath $launcher -Destination $kit
Copy-Item -LiteralPath "$PSScriptRoot/PLAYER-KIT.md" -Destination "$kit/README.md"
Write-Output $kit
