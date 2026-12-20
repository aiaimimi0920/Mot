param([switch]$Measure)

$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
$stdout = [Console]::OpenStandardOutput()
Add-Type -AssemblyName System.Speech
$synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
$voices = $synth.GetInstalledVoices() | Where-Object { $_.Enabled }
$zhVoice = $voices | Where-Object { $_.VoiceInfo.Culture.Name -like 'zh-*' } | Select-Object -First 1
if ($null -ne $zhVoice) {
    $synth.SelectVoice($zhVoice.VoiceInfo.Name)
}

function Write-Header($metadata) {
    $json = ConvertTo-Json -InputObject $metadata -Compress
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json + "`n")
    $stdout.Write($bytes, 0, $bytes.Length)
}

Write-Header @{ ok = $true; ready = $true; voice = $synth.Voice.Name }
$stdout.Flush()

$wav = $null
while ($null -ne ($line = [Console]::In.ReadLine())) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    if ($Measure) { $received = [Diagnostics.Stopwatch]::GetTimestamp() }
    $req = $line | ConvertFrom-Json
    if ($null -eq $wav) {
        $wav = [IO.MemoryStream]::new()
    } else {
        $wav.SetLength(0)
        $wav.Position = 0
    }
    $completed = $false
    try {
        try {
            $synth.Rate = [int]$req.rate
            $synth.SetOutputToWaveStream($wav)
            if ($Measure) { $speaking = [Diagnostics.Stopwatch]::GetTimestamp() }
            $synth.Speak([string]$req.text)
            if ($Measure) { $spoken = [Diagnostics.Stopwatch]::GetTimestamp() }
            $synth.SetOutputToNull()
            if ($Measure) { $detached = [Diagnostics.Stopwatch]::GetTimestamp() }
        } catch {
            try { $synth.SetOutputToNull() } catch {}
            Write-Header @{ id = $req.id; ok = $false; error = $_.Exception.Message }
            $stdout.Flush()
            continue
        }

        # After writing a header, a pipe error must terminate the worker rather
        # than append an error header inside a truncated WAV payload.
        $header = @{ id = $req.id; ok = $true; voice = $synth.Voice.Name; wav_len = $wav.Length }
        if ($Measure) {
            $msPerTick = 1000.0 / [Diagnostics.Stopwatch]::Frequency
            $header.timing_ms = @{
                setup = ($speaking - $received) * $msPerTick
                speak = ($spoken - $speaking) * $msPerTick
                detach = ($detached - $spoken) * $msPerTick
            }
        }
        Write-Header $header
        $wav.WriteTo($stdout)
        $stdout.Flush()
        $completed = $true
    } finally {
        if (-not $completed -or $wav.Capacity -gt 1MB) {
            $wav.Dispose()
            $wav = $null
        }
    }
}
if ($null -ne $wav) { $wav.Dispose() }
