# Control inputs are fixed even when the older planner recommends a detour.
$cases['adapt-clear']=@('快制,快制,快制,快制,快制','2/2,4/4,6/6,8/7,10/8','快制,快制,快制,快制,快制','Won')
$cases['adapt-stay']=@('快制,快制,快制,快制,稳制,稳制','2/2,4/4,6/6,8/8,9/8,10/8','快制,快制,快制,快制,稳制,稳制','Won')
$cases['adapt-known']=@('快制,快制,快制,快制,精制,稳制,稳制','2/2,4/4,6/6,8/8,10/10,11/10,12/10','快制,快制,快制,快制,精制,稳制,稳制','Won')
$cases['adapt-equal']=@('快制,快制,快制,精制,稳制','2/2,4/4,6/6,8/8,10/8','快制,快制,快制,精制,稳制','Won')
$cases['adapt-tight']=@('快制,快制,快制','2/2,4/4,6/6','快制,快制,快制,-','Playing')
$cases['adapt-gain']=@('快制,快制,快制,快制,稳制,稳制','2/2,4/4,6/6,8/8,9/8,10/8','快制,快制,快制,快制,稳制,稳制','Won')

function Test-AdaptivePlan($frame,$step,$button) {
    $cost=@{
        'adapt-clear'=@(5,4,3,2,1)
        'adapt-stay'=@(5,4,3,2,2,1)
        'adapt-known'=@(6,5,4,3,3,2,1)
        'adapt-equal'=@(5,4,3,2,1)
        'adapt-tight'=@(5,4,3)
        'adapt-gain'=@(6,6,4,2,2,1)
    }[$profileName][$step]
    $card=$frame.suggestion
    $review=$step -eq 3 -and $button -ceq '快制'
    $reason=if ($review) {'public_risk_recheck'} elseif ($button -ceq '精制') {'public_risk_detour'} else {'public_declared_plan'}
    if ($card.reason -cne $reason -or !$card.explanation.Contains("$cost 拍的走法") -or
        $card.explanation.Contains('偏差') -or $card.explanation.Contains('连续')) {
        throw "wrong route: $step $($card.reason) $($card.explanation)"
    }
    if ($review -and (!$card.explanation.Contains('产=8，温=7') -or
        !$frame.observed_change.Contains('修正估计：产=8，温=8') -or
        !$frame.observed_change.Contains('不增加拍数'))) {throw 'incomplete feedback estimate'}
    if ($step -eq 4 -and $profileName -ceq 'adapt-known' -and !$frame.observed_change.Contains('连续 4 次')) {
        throw 'missing sustained deviation'
    }
}
