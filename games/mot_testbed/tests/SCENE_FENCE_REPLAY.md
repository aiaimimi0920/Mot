# Offline scene-switch replays

These use the real Mot Godot shell and SDK receiver but no Hub, model, or voice service.
Origin and voice URLs are forced to localhost port 1; confirm that port is unused.
The game itself opens its usual ephemeral loopback receiver in the test process.
Each test removes inherited Mot session tokens and forces the default scenario.

Use a disposable copy of this Godot project; import it first. Set APPDATA and
LOCALAPPDATA to disposable directories for the engine processes so settings/logs
cannot touch a live profile. These are examples for an isolated PowerShell child:

    $env:APPDATA = Join-Path $scratch 'profile'
    $env:LOCALAPPDATA = Join-Path $scratch 'local-profile'
    & $godot --headless --path $project --editor --import --quit
    & $godot --headless --path $project --script res://tests/scene_chat_fence.gd --quit-after 500
    & $godot --headless --path $project --script res://tests/scene_move_fence.gd --quit-after 500

Check the test process exits with code 0 and prints the receipt/assertions.
Chat checks one new visible reply and zero stale attempts on switching A → B → A.
Movement switches while a real Sokoban move is active, rejects stale movement, and
checks a duplicate fresh receipt cannot advance the new board twice. This does
not verify microphone, audio playback, network delivery, or live account state.
