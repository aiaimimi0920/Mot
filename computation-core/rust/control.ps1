param([Parameter(Mandatory)][ValidateSet('open','status','health','ask_next','observe','decline','confirm','receipt','memory','remember','forget','close','stop','presence')][string]$Op,
      [string]$Ticket,[string]$Key,[string]$Value,[switch]$Consent)
$ErrorActionPreference='Stop'
if (!$env:MOT_COMPANION_TOKEN){throw 'Set MOT_COMPANION_TOKEN in the local client environment first'}
$address=$env:MOT_LISTEN
if (!$address){$address='127.0.0.1:37640'}
$uri=[uri]("tcp://"+$address)
$ip=[Net.IPAddress]::Parse($uri.DnsSafeHost)
if (![Net.IPAddress]::IsLoopback($ip)){throw 'Only a numeric loopback address is accepted'}
$q=@{token=$env:MOT_COMPANION_TOKEN;op=$Op}
if ($Ticket){$q.ticket=$Ticket};if ($Key){$q.key=$Key};if ($Value){$q.value=$Value};if ($Consent){$q.consent=$true}
$utf8=[Text.UTF8Encoding]::new($false)
$client=[Net.Sockets.TcpClient]::new($ip.AddressFamily)
try{
    $client.Connect($ip,$uri.Port)
    $stream=$client.GetStream();$stream.ReadTimeout=100000
    $body=$utf8.GetBytes(($q|ConvertTo-Json -Compress)+"`n");$stream.Write($body,0,$body.Length)
    $reply=([IO.StreamReader]::new($stream,$utf8)).ReadLine()|ConvertFrom-Json
    if (!$reply.ok){
        if ($reply.error -eq 'public_board_unavailable'){throw 'companion: public_board_unavailable — 当前公开棋盘信息不足，无法判断是否有解。'}
        throw "companion: $($reply.error)"
    }
    $reply.result
}finally{$client.Dispose()}
