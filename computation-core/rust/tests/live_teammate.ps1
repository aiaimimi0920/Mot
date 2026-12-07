# Independent Godot button driver (hint_player.gd); never send a queue command.
function Test-Teammate {
    Start-TestAgent
    if (!(Open-TestSession)){throw 'explicit player grant missing'}
    $first=View-TestFrame
    if ($first.turn -ne 0 -or $first.chat_delivered){throw 'unexpected opening'}
    $style=Receive-Control (Send-Control @{op='remember';key='style';value='warm';consent=$true})
    if (!$style.saved){throw 'warm style not accepted'}
    $mode=Receive-Control (Send-Control @{op='presence';value='on_request'})
    $hole=Next-PlayerFrame $first
    $ask=Receive-Control (Send-Control @{op='ask_next'})
    $spec=[IO.File]::ReadAllText("$PSScriptRoot/teammate-public.json",$utf8)|ConvertFrom-Json
    if ($mode.mode -ne 'on_request' -or $hole.chat_delivered -or $ask.choice -cne $spec.choice -or
        !$ask.why.Contains($spec.fact) -or !$ask.reply -or $ask.PSObject.Properties.Name -contains 'ticket'){throw 'missing optional evidence-based repair answer'}
    $mode=Receive-Control (Send-Control @{op='presence';value='timely'})
    if ($mode.mode -ne 'timely'){throw 'presence not accepted'}
    $fixed=Next-PlayerFrame $hole
    $next=Next-PlayerFrame $fixed
    if ($next.status -ne 'Playing' -or $next.chat_delivered){throw 'expected quiet adjacent beat'}
    Start-Sleep -Seconds 13
    $same=View-TestFrame
    if ($same.rev -ne $next.rev -or $same.delta -ne 'unchanged' -or $same.chat_delivered){throw 'idle board repeated'}
    $sid=Recovery-ActiveSession
    if (!$sid){throw 'active synthetic player session missing'}
    Decide 'revoke-session' @{session_id=$sid}
    if ((Resident-Health).authorized -ne $false){throw 'revoked session still active'}
    Expect-ControlError @{op='ask_next'} 'not_connected'
    [IO.File]::WriteAllText("$game/player-step-3",'',$utf8)
    Wait-Until {Test-Path -LiteralPath "$game/teammate-finished"} 'player click after withdrawal'
    Start-Sleep -Seconds 5
    if ((Resident-Health).authorized -ne $false -or (Pending queue_prompts)){throw 'unexpected authority after player click'}
    $exit=Stop-EpochCandidate
    [IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
    if (!$origin.WaitForExit(10000) -or $origin.ExitCode -ne 0){throw 'game shutdown failed'}
    $lines=[IO.File]::ReadAllLines("$work/game.log")
    $public=@($lines -match '^TEAM_PUBLIC ')
    $sha=[Security.Cryptography.SHA256]::Create()
    try {$digest=[BitConverter]::ToString($sha.ComputeHash($utf8.GetBytes($spec.line))).Replace('-','').ToLowerInvariant()}finally{$sha.Dispose()}
    if ($public.Count -ne 4 -or $public[0] -notmatch '^TEAM_PUBLIC 1 1 ' -or $public[1] -notmatch '^TEAM_PUBLIC 2 0 ' -or
        @($lines -eq "HINT_LABEL $digest").Count -ne 1 -or @($lines -match '^HINT_LABEL ').Count -ne 1 -or
        @($lines -eq 'TRIAL_CHAT_PLAYER_ONLY').Count -ne 1 -or @($lines -match '^TRIAL_(EFFECT|CHAT_WRONG_AUDIENCE)').Count){throw 'public repair, label or effects mismatch'}
    [ordered]@{source='headless Field Trials + paired loopback Hub + Rust; synthetic player';trial='09-09';epoch=$first.epoch;
        turns=@(0,$hole.turn,$fixed.turn,$next.turn);public_revs=@($first.rev,$hole.rev,$fixed.rev,$next.rev,$same.rev);
        manual_public_frames=$public;asked_after_setback=$ask;style='warm';presence=@('on_request','timely');
        visible_repair_label=$digest;player_only_messages=1;idle_seconds=13;manual_clicks=4;revoked_query='not_connected';remote_moves=0;
        exe_sha256=$agentSha;hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;agent_exit=$exit;game_exit=$origin.ExitCode}
}
