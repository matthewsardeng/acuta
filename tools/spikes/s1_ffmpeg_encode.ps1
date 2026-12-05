$ErrorActionPreference = "Stop"
$cores = [Environment]::ProcessorCount

function Invoke-EncoderBench {
    param(
        [string]$Label,
        [string]$Arguments,
        [int]$ExpectedFrames,
        [string]$OutFile
    )
    if (Test-Path $OutFile) { Remove-Item $OutFile -Force }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = (Get-Command ffmpeg).Source
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardOutput = $true
    $psi.CreateNoWindow = $true

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = [System.Diagnostics.Process]::Start($psi)
    $stderrTask = $proc.StandardError.ReadToEndAsync()
    $exited = $proc.WaitForExit(20000)
    if (-not $exited) {
        try { $proc.Kill(); $proc.WaitForExit(3000) | Out-Null } catch {}
        Write-Output "$Label : TIMEOUT (>20s)"
        if (Test-Path $OutFile) { Remove-Item $OutFile -Force -ErrorAction SilentlyContinue }
        return
    }
    $stderr = $stderrTask.Result
    $sw.Stop()

    $wall = $sw.Elapsed.TotalSeconds
    $cpuSec = $proc.TotalProcessorTime.TotalSeconds
    $cpuPct = if ($wall -gt 0) { ($cpuSec / ($wall * $cores)) * 100.0 } else { 0.0 }
    $fps = if ($wall -gt 0) { $ExpectedFrames / $wall } else { 0.0 }

    if ($proc.ExitCode -ne 0) {
        $firstErr = ($stderr -split "`r?`n" | Where-Object { $_ -match "Error|Cannot|failed|Impossible" } | Select-Object -First 2) -join " | "
        Write-Output "$Label : FAILED (exit=$($proc.ExitCode)) $firstErr"
        return
    }

    $probe = & ffprobe -hide_banner -v error -select_streams v:0 `
        -show_entries stream=codec_name,width,height,pix_fmt,color_space,color_primaries,color_transfer,color_range `
        -of compact=p=0:nk=0 $OutFile
    $sizeMb = (Get-Item $OutFile).Length / 1MB

    $kfTimes = & ffprobe -hide_banner -v error -select_streams v:0 -skip_frame nokey `
        -show_entries frame=pts_time -of csv=p=0 $OutFile | Select-Object -First 4
    $gopSummary = ($kfTimes -join ",")

    Write-Output ("$Label : OK | wall={0:F2}s ({1:F1} fps) | cpuTime={2:F3}s cpuPct={3:F2}% | size={4:F2}MB | kfs=[{5}] | {6}" -f `
        $wall, $fps, $cpuSec, $cpuPct, $sizeMb, $gopSummary, $probe)
    Remove-Item $OutFile -Force
}

Write-Output "=== Spike S1: FFmpeg GPU Zero-Copy Encode @ 2560x1440@144 (fMP4, GOP=72=0.5s, BT.709 limited) ==="
$tmpBase = Join-Path $env:TEMP ("recorder_s1_" + [guid]::NewGuid().ToString("N"))

$f1 = "$tmpBase-hevc-unpaced.mp4"
Invoke-EncoderBench `
    -Label "hevc_nvenc (D3D11 hwframes, unpaced 720f)" `
    -ExpectedFrames 720 `
    -OutFile $f1 `
    -Arguments "-y -hide_banner -loglevel error -init_hw_device d3d11va=d3d:0 -filter_hw_device d3d -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=5`" -vf `"format=nv12,hwupload`" -c:v hevc_nvenc -preset p4 -rc constqp -qp 20 -g 72 -bsf:v hevc_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0 -movflags frag_keyframe+empty_moov `"$f1`""

$f2 = "$tmpBase-hevc-paced.mp4"
Invoke-EncoderBench `
    -Label "hevc_nvenc (D3D11 hwframes, paced 144Hz 5s)" `
    -ExpectedFrames 720 `
    -OutFile $f2 `
    -Arguments "-y -hide_banner -loglevel error -re -init_hw_device d3d11va=d3d:0 -filter_hw_device d3d -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=5`" -vf `"format=nv12,hwupload`" -c:v hevc_nvenc -preset p4 -rc constqp -qp 20 -g 72 -bsf:v hevc_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0 -movflags frag_keyframe+empty_moov `"$f2`""

$f3 = "$tmpBase-av1.mp4"
Invoke-EncoderBench `
    -Label "av1_nvenc (D3D11 hwframes, unpaced 720f)" `
    -ExpectedFrames 720 `
    -OutFile $f3 `
    -Arguments "-y -hide_banner -loglevel error -init_hw_device d3d11va=d3d:0 -filter_hw_device d3d -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=5`" -vf `"format=nv12,hwupload`" -c:v av1_nvenc -preset p4 -rc constqp -qp 22 -g 72 -bsf:v av1_metadata=color_primaries=1:transfer_characteristics=1:matrix_coefficients=1:color_range=tv -movflags frag_keyframe+empty_moov `"$f3`""

$f4 = "$tmpBase-h264.mp4"
Invoke-EncoderBench `
    -Label "h264_nvenc (D3D11 hwframes, unpaced 720f)" `
    -ExpectedFrames 720 `
    -OutFile $f4 `
    -Arguments "-y -hide_banner -loglevel error -init_hw_device d3d11va=d3d:0 -filter_hw_device d3d -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=5`" -vf `"format=nv12,hwupload`" -c:v h264_nvenc -preset p4 -rc constqp -qp 20 -g 72 -bsf:v h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0 -movflags frag_keyframe+empty_moov `"$f4`""

$f5 = "$tmpBase-d3d12va.mp4"
Invoke-EncoderBench `
    -Label "hevc_d3d12va (D3D12VA hwframes, unpaced 288f)" `
    -ExpectedFrames 288 `
    -OutFile $f5 `
    -Arguments "-y -hide_banner -loglevel error -init_hw_device d3d12va=d3d12:0 -filter_hw_device d3d12 -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=2`" -vf `"format=nv12,hwupload`" -c:v hevc_d3d12va -qp 20 -g 72 -bsf:v hevc_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0 -movflags frag_keyframe+empty_moov `"$f5`""

$f6 = "$tmpBase-hevc444.mp4"
Invoke-EncoderBench `
    -Label "hevc_nvenc 4:4:4 (Pristine, unpaced 288f)" `
    -ExpectedFrames 288 `
    -OutFile $f6 `
    -Arguments "-y -hide_banner -loglevel error -f lavfi -i `"color=c=0x1e1e2e:size=2560x1440:rate=144:duration=2`" -vf `"format=yuv444p`" -c:v hevc_nvenc -profile:v rext -preset p4 -rc constqp -qp 18 -g 72 -bsf:v hevc_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0 -movflags frag_keyframe+empty_moov `"$f6`""
