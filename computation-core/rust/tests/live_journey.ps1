# The fixed player and the card issuer run independently. Compare the reply
# visible in the actual Godot control with the observation on each revision.
$profileName=$originEnv.MOT_TEST_JOURNEY
$pairTrial=$profileName.StartsWith('pair-')
$multiTrial=$profileName.StartsWith('multi-')
$triggerTrial=$profileName.StartsWith('trigger-')
$biasTrial=$profileName.StartsWith('bias-')
$riskTrial=$profileName.StartsWith('risk-')
$adaptive=$profileName.StartsWith('adapt-')
$cases=@{
    'journey-gate'    = @('取牌,穿闸,交牌','100,110,111','取牌,穿闸,交牌','Won')
    'journey-rail'    = @('验联票,乘支线,换干线','100,110,111','验联票,乘支线,换干线','Won')
    'journey-reset'   = @('取牌,整理,取牌,穿闸,交牌','100,000,100,110,111','取牌,穿闸,取牌,穿闸,交牌','Won')
    'journey-short'   = @('取牌,整理','100,000','取牌,穿闸,-','Playing')
    'journey-blocked' = @('验联票,乘支线','100,010','验联票,乘支线,-','Playing')
    'journey-stall'   = @('取牌,取牌,取牌,穿闸,交牌','000,000,100,110,111','取牌,取牌,-,穿闸,交牌','Won')
    'stage-winch' = @('压柄,拉盘,压柄,拉盘','10,01,11,02','压柄,拉盘,压柄,拉盘','Won')
    'stage-winch-stall' = @('压柄,压柄,压柄,拉盘,压柄,拉盘','00,00,10,01,11,02','压柄,压柄,-,拉盘,压柄,拉盘','Won')
    'stage-rework' = @('加工,加工,复检,装箱','1100,2200,2000,2010','.,.,复检,装箱','Won')
    'stage-rework-stall' = @('加工,加工,复检,复检,复检,装箱','1100,2200,2200,2200,2000,2010','.,.,复检,复检,-,装箱','Won')
    'pair-heat'    = @('青键,青键','21,42','青键,青键','Won')
    'pair-renamed' = @('晴空,晴空','21,42','晴空,晴空','Won')
    'pair-swap'    = @('白键,白键','21,42','白键,白键','Won')
    'pair-target'  = @('白键,白键','11,22','白键,白键','Won')
    'pair-stall'   = @('青键,青键,白键,青键,灰键','00,00,11,32,42','青键,青键,白键,青键,灰键','Won')
    'pair-tight'   = @('青键,青键,青键,青键','00,00,21,42','青键,青键,青键,青键','Won')
    'multi-free'  = @('快制,快制','222,441','快制,快制','Won')
    'multi-wide'  = @('快制,稳制','222,321','快制,稳制','Won')
    'multi-cool'  = @('稳制,稳制,快制','102,201,420','稳制,稳制,快制','Won')
    'multi-short' = @('稳制','102','-,-','Playing')
    'multi-wait'  = @('等候,等候,等候,快制,快制','003,003,003,222,441','等候,等候,等候,快制,快制','Won')
    'multi-four'  = @('快制,稳制,稳制','2220,3211,4202','快制,稳制,稳制','Won')
    'trigger-high'    = @('快制,快制','222,441','快制,快制','Won')
    'trigger-low'     = @('稳制,稳制,稳制','102,201,300','稳制,稳制,稳制','Won')
    'trigger-chain'   = @('快制','402','快制','Won')
    'trigger-reverse' = @('稳制,稳制,稳制','102,201,300','稳制,稳制,稳制','Won')
    'trigger-gate'    = @('快制,稳制','222,321','快制,稳制','Won')
    'trigger-lock'    = @('稳制,快制','102,321','稳制,快制','Won')
    'trigger-drift'   = @('快制,散热,稳制','242,222,321','快制,散热,稳制','Won')
    'trigger-short'   = @('快制','242','快制,-','Playing')
    'risk-early' = @('快制,快制,快制,稳制,快制','1/2/4,2/4/3,3/6/2,4/6/1,5/8/0','快制,快制,快制,稳制,快制','Won')
    'risk-now'   = @('快制,快制,快制,稳制','1/2/3,2/4/2,3/6/1,4/6/0','快制,快制,快制,稳制','Won')
    'risk-none'  = @('快制,快制,快制','1/2/4,2/4/3,3/6/2','快制,快制,快制,-','Playing')
    'risk-room'  = @('快制,快制,快制,快制,快制','1/2/4,2/4/3,3/6/2,4/8/1,5/10/0','快制,快制,快制,快制,快制','Won')
    'risk-reset' = @('快制,快制,快制,快制,快制','1/2/4,2/4/3,3/6/2,4/7/1,5/8/0','快制,快制,快制,稳制,快制','Won')
    'risk-once'  = @('快制,快制,快制,快制,快制','1/1/4,2/2/3,3/4/2,4/5/1,5/6/0','快制,快制,快制,快制,快制','Won')
}
if ($adaptive) { . "$PSScriptRoot/live_adaptive.ps1" }
if ($biasTrial) {
    $heat=@{
        'bias-clean'=@(0,1,2,3,4,5,6,7,8)
        'bias-once'=@(0,1,3,4,5,6,7,8,9)
        'bias-steady'=@(0,2,4,6,8,10,12,14,16)
        'bias-cool'=@(0,0,0,0,0,0,0,0,0)
        'bias-shift'=@(0,2,4,6,9,12,15,18,21)
        'bias-stop'=@(0,2,4,6,7,8,9,10,11)
        'bias-switch'=@(0,2,4,6,8,10,12,14,16)
        'bias-wave'=@(0,2,3,5,6,8,9,11,12)
    }[$profileName]
    if (!$heat) {throw 'unknown deviation fixture'}
    $press=@('制件')*8 -join ','
    $states=1..8 | ForEach-Object {"$_/$($heat[$_])/$([int](8-$_))"}
    $cases[$profileName]=@($press,($states -join ','),$press,'Won')
}
if (!$PaceUI -or !$HealthyPair -or !$ExplicitLoopback -or !$cases.ContainsKey($profileName)) {
    throw 'requires a journey profile in live.ps1 -ExplicitLoopback -HealthyPair -PaceUI'
}
$presses,$readings,$choices,$terminal=$cases[$profileName]
$expectedChoices=$choices.Split(',')
$count=$presses.Split(',').Count
$i=0
$script:notice=0
$script:click=0
Start-TestAgent
if (!(Open-TestSession)) {throw 'expected isolated fixture grant'}
$v=View-TestFrame
[IO.File]::WriteAllText($originEnv.MOT_FIELD_PANEL_PORT_FILE,"$port",$utf8)
$null=Read-Pace mode $t.quiet
$observations=@()
$tickets=@()
foreach ($turn in 0..($expectedChoices.Count-1)) {
    if ($v.turn -ne $turn -or $v.status -cne 'Playing' -or $v.chat_delivered) {throw "unexpected frame: $turn"}
    $choice=$expectedChoices[$turn]
    if ($choice -cin '.','-') {
        if ($v.suggestion) {throw "unexpected offer: $turn"}
        $expected=$v.advice_explanation
        $why=if ($choice -ceq '.') {'还不能核实题面指定的那件货'}
            elseif ($profileName -ceq 'journey-short') {'至少还需 3 拍'}
            elseif ($profileName -ceq 'journey-blocked') {'已经离开起点'}
            elseif ($riskTrial -or $adaptive) {'若近期偏差延续'}
            elseif ($multiTrial -or $triggerTrial) {'未找到能核实的完整路线'}
            else {'暂停重复操作'}
        if (!$expected -or !$expected.Contains($why)) {throw "wrong interruption reason: $expected"}
    } else {
        if ($v.suggestion.choice -cne $choice -or !$v.suggestion.ticket -or $tickets -ccontains $v.suggestion.ticket) {
            throw "missing, stale or wrong card: $turn"
        }
        $tickets+=$v.suggestion.ticket
        $expected=$v.suggestion.explanation
        if ($adaptive) {
            Test-AdaptivePlan $v $turn $choice
        } elseif ($riskTrial) {
            $reason=if ($choice -ceq '稳制') {'public_risk_detour'} else {'public_declared_plan'}
            $total=if ($profileName -ceq 'risk-now') {4} else {5}
            $temp=if ($turn) {[int]$readings.Split(',')[$turn-1].Split('/')[1]} else {0}
            if ($choice -ceq '快制') {$temp++}
            $base="结束时产=$($turn+1)，温=$temp，电=$($total-$turn-1)"
            if ($v.suggestion.reason -cne $reason -or !$expected.Contains("$($total-$turn) 拍的走法") -or
                !$expected.Contains($base) -or $expected.Contains('偏差')) {throw "wrong risk plan: $turn"}
        } elseif ($biasTrial) {
            $base="结束时产=$($turn+1)，温=$($heat[$turn]+1)，电=$(7-$turn)"
            if ($v.suggestion.reason -cne 'public_declared_plan' -or !$expected.Contains("$($count-$turn) 拍的走法") -or
                !$expected.Contains('触发 1 项事件') -or !$expected.Contains($base)) {throw "wrong declared estimate: $turn"}
        } elseif ($profileName -ceq 'pair-tight' -and $turn -eq 2) {
            if ($v.suggestion.reason -cne 'public_goal_retry' -or !$expected.Contains('再试一次「青键」') -or
                !$expected.Contains('之后可用 2 拍完成') -or !$expected.Contains('若读数仍不变就停')) {
                throw 'retry must be conditional and limited to one press'
            }
        } elseif ($pairTrial -or $multiTrial -or $triggerTrial) {
            $detour=$profileName -ceq 'pair-stall' -and $turn -eq 2
            $reason=if ($detour) {'public_goal_detour'} else {'public_declared_plan'}
            $cost=if ($triggerTrial -and !$turn -and $profileName -cin 'trigger-drift','trigger-short') {2}
                elseif ($multiTrial -or $triggerTrial) {$count-$turn}
                elseif ($profileName -ceq 'pair-stall') {@(2,2,4,2,1)[$turn]}
                elseif ($profileName -ceq 'pair-tight') {@(2,2,0,1)[$turn]}
                else {2-$turn}
            if ($v.suggestion.reason -cne $reason -or !$expected.Contains("$cost 拍的走法") -or
                !$expected.Contains("「$choice」")) {throw "wrong plan: $turn"}
            if ($triggerTrial) {
                # First forecast must not anticipate the unpublished heat spike.
                $pred=if (!$turn -and $profileName -cin 'trigger-drift','trigger-short') {'222'}
                    else {$readings.Split(',')[$turn]}
                $forecast="结束时产=$($pred[0])，温=$($pred[1])，电=$($pred[2])"
                if (!$expected.Contains($forecast)) {throw "wrong forecast: $turn"}
                if ($profileName -cin 'trigger-high','trigger-low','trigger-chain','trigger-reverse') {
                    $events=if ($profileName -ceq 'trigger-chain') {2} else {0}
                    if (!$expected.Contains("触发 $events 项事件")) {throw "wrong event count: $turn"}
                }
            }
        } elseif ($profileName.StartsWith('stage-')) {
            $reason=if ($choice -cin '压柄','复检') {'public_stage_missing'} else {'public_stage_ready'}
            if ($v.suggestion.reason -cne $reason -or !$expected.Contains("「$choice」")) {throw "wrong prerequisite: $turn"}
        } else {
            $stage=@{'取牌'=1;'验联票'=1;'穿闸'=2;'乘支线'=2;'交牌'=3;'换干线'=3}[$choice]
            $reason=@('','public_journey_prepare','public_journey_depart','public_journey_finish')[$stage]
            if ($v.suggestion.reason -cne $reason -or !$expected.Contains("第 $stage/3 阶段")) {throw "wrong stage: $turn"}
        }
    }
    if (!$turn -and $v.observed_change) {throw 'fabricated initial transition'}
    if ($profileName.StartsWith('stage-rework') -and $turn -le 2) {
        if ($v.observed_change) {throw 'fabricated transition before verified batch'}
    } elseif ($pairTrial -and $turn) {
        $change=if ($profileName -ceq 'pair-stall') {@('','从 6 变为 6','暂时避开','从 6 变为 4','从 4 变为 1')[$turn]}
            elseif ($profileName -ceq 'pair-tight') {@('','从 6 变为 6','连续两次读数没变','从 6 变为 3')[$turn]}
            elseif ($profileName -ceq 'pair-target') {'从 4 变为 2'}
            else {'从 6 变为 3'}
        if ($change -and (!$v.observed_change -or !$v.observed_change.Contains($change))) {throw "wrong gap: $turn"}
        if (!$change -and $v.observed_change) {throw "unexpected progress: $turn"}
    } elseif ($triggerTrial -and $turn -eq 1 -and $profileName -cin 'trigger-gate','trigger-drift','trigger-short') {
        if ($v.observed_change) {throw 'previous button no longer in menu'}
    } elseif (($multiTrial -or $triggerTrial) -and $turn) {
        $gap=switch ($profileName) {
            'multi-free'  {5,2,0}
            'multi-wide'  {5,2,0}
            'multi-cool'  {5,3,1,0}
            'multi-short' {5,3}
            'multi-wait'  {5,5,5,5,2,0}
            'multi-four'  {7,4,1,0}
            'trigger-high'    {5,2,0}
            'trigger-low'     {5,3,1,0}
            'trigger-reverse' {4,2,1,0}
            'trigger-lock'    {5,3,0}
            'trigger-drift'   {5,4,2,0}
        }
        $change="从 $($gap[$turn-1]) 变为 $($gap[$turn])"
        if (!$v.observed_change -or !$v.observed_change.Contains($change)) {throw "wrong resource gap: $turn"}
    } elseif ($adaptive -and $turn) {
        if ($presses.Split(',')[$turn-1] -ceq '精制') {
            if ($v.observed_change) {throw 'previous button no longer available'}
        } elseif (!$v.observed_change.Contains('各表到目标范围的总差距')) {throw "missing gap: $turn"}
    } elseif ($riskTrial -and $turn) {
        $change=[string]$v.observed_change
        if ($choice -ceq '稳制') {
            $why=if ($profileName -ceq 'risk-now') {'超出读数范围或拍末限制'} else {'后续可能无法按时达标'}
            if (!$change.Contains('连续 3 次与题面预测相差温+1') -or !$change.Contains($why)) {throw 'missing local risk explanation'}
        }
        $adjusted=$profileName -ceq 'risk-room' -and $turn -eq 3
        if ($change.Contains('修正估计：') -ne $adjusted) {throw "wrong local forecast: $turn"}
    } elseif ($biasTrial -and $turn) {
        $change="从 $(18-2*$turn) 变为 $(16-2*$turn)"
        if (!$v.observed_change -or !$v.observed_change.Contains($change)) {throw "wrong settled gap: $turn"}
        # Predictions at turn N are for N+1, before the next button press.
        # A change in the environment cannot be known on its first occurrence.
        $offset=switch ($profileName) {
            'bias-steady' {if ($turn -ge 3) {1}}
            'bias-cool'   {if ($turn -ge 3) {-1}}
            'bias-shift'  {if ($turn -eq 3) {1} elseif ($turn -ge 6) {2}}
            'bias-stop'   {if ($turn -eq 3) {1}}
            'bias-switch' {if ($turn -ge 6) {1}}
        }
        $adjusted=$v.observed_change.Contains('修正估计：')
        if ($offset) {
            $next="修正估计：产=$($turn+1)，温=$($heat[$turn]+1+$offset)，电=$(7-$turn)。"
            if (!$v.observed_change.Contains($next)) {throw "wrong local correction: $turn"}
        } elseif ($adjusted) {throw "unsupported correction: $turn"}
        $withdraw=$turn -eq 4 -and $profileName -cin 'bias-shift','bias-stop'
        if ($v.observed_change.Contains('暂停修正') -ne $withdraw) {throw "wrong withdrawal: $turn"}
    } elseif ($turn) {
        $change=switch ($readings.Split(',')[$turn-1]) {
            '100' {'准备条件已核实'}
            '110' {'收尾尚未完成'}
            '010' {'准备条件未通过核对'}
            '000' {if ($profileName -ceq 'journey-stall') {'阶段没有变化'} else {'回到准备阶段'}}
            '00' {'阶段没有变化'}
            '10' {'闸已压下'}
            '11' {'闸已压下'}
            '01' {'高度上升，闸已松开'}
            '2200' {'阶段没有变化'}
            '2000' {'返工标记已清除'}
        }
        if (!$change -or !$v.observed_change.Contains($change)) {throw "missing transition: $turn"}
    }
    if ($v.observed_change) {$expected+="`n"+$v.observed_change}
    Press-Pace Ask
    $ui=Read-Pace reply $expected
    if ($ui.reply -cne $expected) {throw "ask and observation disagree: $turn"}
    $observations+=[ordered]@{turn=$turn;rev=$v.rev;choice=$v.suggestion.choice;reason=$v.suggestion.reason;label=$ui.reply}
    if ($turn -lt $count) {
        $rev=$v.rev
        $v=Next-PlayerFrame $v
        if ($v.rev -le $rev) {throw 'stale frame'}
    }
}
if ($v.turn -ne $count -or $v.status -cne $terminal -or $v.suggestion -or
    $v.chat_delivered -or (Pending queue_prompts) -or (Test-Path "$work/$profileName.sqlite*")) {
    throw 'unexpected terminal state or side effect'
}
$agentExit=Stop-EpochCandidate
[IO.File]::WriteAllText("$game/stop.fixture",'',$utf8)
if (!$origin.WaitForExit(10000) -or $origin.ExitCode) {throw 'game exit failed'}
$lines=[IO.File]::ReadAllLines("$work/game.log")
$buttons=@($lines -cmatch '^GOAL_UI ' | ForEach-Object {$_.Substring(8) | ConvertFrom-Json})
$gauges=foreach ($button in $buttons) {
    $s=$button.state
    if ($profileName -cin 'journey-rail','journey-blocked') {"$($s.验票)$($s.站)$($s.目的地)"}
    elseif ($profileName.StartsWith('stage-winch')) {"$($s.压闸)$($s.高度)"}
    elseif ($profileName.StartsWith('stage-rework')) {"$($s.生产)$($s.返工)$($s.装箱)$($s.拒收)"}
    elseif ($profileName -ceq 'pair-renamed') {"$($s.光)$($s.热)"}
    elseif ($pairTrial) {"$($s.暖)$($s.湿)"}
    elseif ($adaptive) {"$($s.产)/$($s.温)"}
    elseif ($biasTrial -or $riskTrial) {"$($s.产)/$($s.温)/$($s.电)"}
    elseif ($multiTrial -or $triggerTrial) {"$($s.产)$($s.温)$($s.电)$($s.印)"}
    else {"$($s.铭牌)$($s.房间)$($s.交付)"}
}
if (($buttons.turn -join ',') -ne (1..$count -join ',') -or ($buttons.button -join ',') -cne $presses -or
    ($gauges -join ',') -cne $readings -or @($lines -match '^HINT_PLAYER_STEP ').Count -ne $count -or
    @($lines -match '^TRIAL_(CHAT|EFFECT|TRANSPORT_FAILURE)|SCRIPT ERROR').Count) {throw 'wrong player controls, readings or side effects'}
[ordered]@{source="$profileName; headless Godot, loopback Hub, Rust Agent";exe_sha256=$agentSha;
    hub_sha256=(Get-FileHash $hub.StartInfo.FileName).Hash;buttons=$buttons;observations=$observations;
    terminal=$v.status;agent_exit=$agentExit;game_exit=$origin.ExitCode;remote_moves=0;chat_deliveries=0}
