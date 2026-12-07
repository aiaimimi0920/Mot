# Test player's local review, never a Hub action or an input to the game.
function Test-LossReview($repeat){
    $health=Receive-Control (Send-Control @{op='health'})
    if ($health.session -ne 'authorized' -or $repeat.delta -ne 'unchanged'){throw 'expected authorized replay'}
    $card=(Receive-Control (Send-Control @{op='review_learning'})).proposal
    $again=(Receive-Control (Send-Control @{op='review_learning'})).proposal
    if (!$card.ticket -or $card.ticket -ne $again.ticket -or $card.value -ne 'shared_retry' -or $card.key -ne 'milestone'){throw 'review not bound to observed loss'}
    $before=Receive-Control (Send-Control @{op='memory'})
    if ($null -ne $before.milestone){throw 'pending review was persisted'}
    $vote=@{op='decide_learning';ticket=$card.ticket;approved=$true}
    if (!(Receive-Control (Send-Control $vote)).saved){throw 'approval failed'}
    $after=Receive-Control (Send-Control @{op='memory'})
    if ($after.milestone -ne 'shared_retry'){throw 'review not saved'}
    Expect-ControlError $vote 'invalid_review'
    if ($SceneRecall){
        if ($card.public_trial -notmatch '^[0-9]{2}-[0-9]{2}$'){throw 'missing reviewed scene'}
    }elseif (!(Receive-Control (Send-Control @{op='forget';key='milestone'})).deleted){throw 'withdrawal failed'}
    @{ticket=$card.ticket;approved=$after.milestone;pending_value=$before.milestone;replay_error='invalid_review';delta=$repeat.delta;public_trial=$card.public_trial}
}
function Read-RetryReply {
    Start-Sleep -Milliseconds 1150
    $r=Receive-Control (Send-Control @{op='ask_retry'})
    if ($r.PSObject.Properties.Name -notcontains 'reply'){throw 'missing reply field'}
    $r.reply
}
