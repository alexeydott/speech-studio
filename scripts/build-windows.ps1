[CmdletBinding()]
param([switch]$Standalone, [string]$OutputPath)

$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'windows-crt.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repoRoot 'desktop/src-tauri/target' }
$output = if ($OutputPath) { [IO.Path]::GetFullPath($OutputPath) } else { Join-Path $repoRoot 'speech-studio.exe' }
$previousTargetDir = $env:CARGO_TARGET_DIR
$previousCRT = $env:SPEECH_STUDIO_STANDALONE_CRT
$previousOMP = $env:SPEECH_STUDIO_STANDALONE_OPENMP
$previousRequire = $env:SPEECH_STUDIO_REQUIRE_STANDALONE

$running = Get-Process -Name 'speech-studio' -ErrorAction SilentlyContinue |
    Where-Object Path -EQ $output
if ($running) { throw "Close $output before rebuilding." }

Push-Location $repoRoot
try {
    & npm.cmd --prefix frontend run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed (exit $LASTEXITCODE)." }

    $env:CARGO_TARGET_DIR = $targetDir
    if ($Standalone) {
        $runtime = Resolve-PinnedWindowsCrt
        $env:SPEECH_STUDIO_STANDALONE_CRT = $runtime.CRT
        $env:SPEECH_STUDIO_STANDALONE_OPENMP = $runtime.OMP
        $env:SPEECH_STUDIO_REQUIRE_STANDALONE = '1'
    } else {
        $env:SPEECH_STUDIO_STANDALONE_CRT = $null
        $env:SPEECH_STUDIO_STANDALONE_OPENMP = $null
        $env:SPEECH_STUDIO_REQUIRE_STANDALONE = $null
    }
    & npm.cmd --prefix desktop run build -- --target $target -- --locked
    if ($LASTEXITCODE -ne 0) { throw "Tauri build failed (exit $LASTEXITCODE)." }

    $binaryName = (Get-Content -LiteralPath 'desktop/src-tauri/tauri.windows.conf.json' -Raw | ConvertFrom-Json).mainBinaryName
    $builtExe = Join-Path $targetDir "$target/release/$binaryName.exe"
    Copy-Item -LiteralPath $builtExe -Destination $output -Force
    if (-not $Standalone) { New-Item -ItemType File -Path (Join-Path $repoRoot 'portable.flag') -Force | Out-Null }
    Write-Host "Built $output"
}
finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
    $env:SPEECH_STUDIO_STANDALONE_CRT = $previousCRT
    $env:SPEECH_STUDIO_STANDALONE_OPENMP = $previousOMP
    $env:SPEECH_STUDIO_REQUIRE_STANDALONE = $previousRequire
    Pop-Location
}
