param([string]$Destination = "$PSScriptRoot/target/local-candidate",
      [string]$Executable = "$PSScriptRoot/target/debug/mot-companiond.exe")
$ErrorActionPreference='Stop'
# Copy an existing build only. Never import a profile, pairing, database or log.
$exe=Get-Item -LiteralPath $Executable
if ($exe.PSIsContainer -or $exe.Name -ne 'mot-companiond.exe'){throw 'Expected an existing mot-companiond.exe build'}
if (Test-Path -LiteralPath $Destination){throw 'Destination already exists; choose a new directory'}
$dir=New-Item -ItemType Directory -Path $Destination
foreach ($file in $exe.FullName,"$PSScriptRoot/control.ps1","$PSScriptRoot/LOCAL.md"){
    Copy-Item -LiteralPath $file -Destination $dir.FullName
}
Write-Host "Local candidate: $($dir.FullName)"
