param([ValidateSet('field','chest','manual','exchange','play-exchange')][string]$Case='field',
      [string]$Release='C:/Users/Public/Project/Mot/release-artifacts/desktop-v0.0.1-20261127-agent-loop-models-r4',
      [string]$Godot='C:/Users/Public/nas_home/AI/GameEditor/godot_e2e/bin/godot.windows.editor.x86_64.exe')
$ErrorActionPreference='Stop'
$tests="$PSScriptRoot/computation-core/rust/tests"
$profileName=[IO.File]::ReadAllText("$PSScriptRoot/profile.txt")
if($profileName -cnotin 'ten-local','exchange-local'){throw 'unknown kit profile'}
if($Case -in 'field','exchange','play-exchange'){
    $prev=$env:MOT_TEST_PACE_PROFILE
    $prevEntry=$env:MOT_TEST_EXCHANGE_ENTRY
    try{
        if($Case -ne 'field' -and $profileName -ne 'exchange-local'){throw 'exchange candidate required'}
        $env:MOT_TEST_EXCHANGE_ENTRY=switch($Case){'exchange'{'check'} 'play-exchange'{'play'} default{''}}
        $env:MOT_TEST_PACE_PROFILE=$profileName
        & "$tests/live.ps1" -Release $Release -Godot $Godot -ExplicitLoopback -HealthyPair -PaceUI
    }finally{$env:MOT_TEST_PACE_PROFILE=$prev;$env:MOT_TEST_EXCHANGE_ENTRY=$prevEntry}
}else{
    $panel=if($Case -eq 'manual'){'manual'}else{'success'}
    $select=@{}
    if($profileName -ceq 'exchange-local'){$select=@{Architecture=$true;ArchitectureProfile=$profileName}}
    & "$tests/live_chest_preflight.ps1" -Release $Release -Godot $Godot -TenRounds -PanelCase $panel @select
}
