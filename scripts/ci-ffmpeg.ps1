$ErrorActionPreference = 'Stop'

$url = 'https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-N-127021-ge0c94b2d1c-win64-gpl.zip'
$sha256 = '85c4a4636b93d681a07588ffa6f1d8f5c064d9c3fb0622066662906b6fd718a1'
$archive = Join-Path $env:RUNNER_TEMP 'speech-studio-ffmpeg.zip'
$destination = Join-Path $env:RUNNER_TEMP 'speech-studio-ffmpeg'
Invoke-WebRequest -Uri $url -OutFile $archive -MaximumRetryCount 3 -RetryIntervalSec 5
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha256) {
    throw 'FFmpeg archive SHA-256 does not match'
}
Expand-Archive -LiteralPath $archive -DestinationPath $destination
$ffmpeg = Get-ChildItem -LiteralPath $destination -Recurse -File -Filter 'ffmpeg.exe' | Select-Object -First 1
if (!$ffmpeg -or !(Test-Path -LiteralPath (Join-Path $ffmpeg.Directory.FullName 'ffprobe.exe') -PathType Leaf)) {
    throw 'FFmpeg archive must contain ffmpeg.exe and ffprobe.exe in the same directory'
}
Add-Content -LiteralPath $env:GITHUB_PATH -Value $ffmpeg.Directory.FullName -Encoding utf8
