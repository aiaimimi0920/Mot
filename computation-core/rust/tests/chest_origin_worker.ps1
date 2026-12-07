# Apply the verified r4-only worker change to an isolated game copy, never release assets.
function Set-ChestOriginWorker([string]$Game) {
    $target = (Resolve-Path "$PSScriptRoot/../target").Path.TrimEnd('\') + '\'
    $file = Get-Item -LiteralPath "$Game/addons/g2a_origin/g2a_origin_sdk.gd" -ErrorAction Stop
    if (!$file.FullName.StartsWith($target,[StringComparison]::OrdinalIgnoreCase)) {throw 'Expected isolated target directory'}
    for ($entry=$file; $entry; $entry=(Get-Item -LiteralPath (Split-Path -Parent $entry.FullName))) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Unexpected link in game copy'}
        if ($entry.FullName -eq $target.TrimEnd('\')) {break}
    }
    if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne 'A6742A67E944B9F1D88A3EA27CD6310E1998E86FB8AC84486E55968B0223FA08') {
        throw 'Unreviewed GodotDemo SDK; verify its worker before staging'
    }
    $text=[IO.File]::ReadAllText($file.FullName)
    [IO.File]::WriteAllText($file.FullName,$text.Replace('_http_worker.use_threads = true','_http_worker.use_threads = false'),[Text.UTF8Encoding]::new($false))
}
