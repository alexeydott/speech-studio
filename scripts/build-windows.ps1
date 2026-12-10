$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$targetDir = Join-Path $repoRoot 'desktop/src-tauri/target'
$output = Join-Path $repoRoot 'speech-studio.exe'
$previousTargetDir = $env:CARGO_TARGET_DIR

$running = Get-Process -Name 'speech-studio' -ErrorAction SilentlyContinue |
    Where-Object Path -EQ $output
if ($running) { throw "Close $output before rebuilding." }

Push-Location $repoRoot
try {
    & npm.cmd --prefix frontend run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed (exit $LASTEXITCODE)." }

    $env:CARGO_TARGET_DIR = $targetDir
    & npm.cmd --prefix desktop run build -- --target $target -- --locked
    if ($LASTEXITCODE -ne 0) { throw "Tauri build failed (exit $LASTEXITCODE)." }

    $binaryName = (Get-Content -LiteralPath 'desktop/src-tauri/tauri.windows.conf.json' -Raw | ConvertFrom-Json).mainBinaryName
    $builtExe = Join-Path $targetDir "$target/release/$binaryName.exe"
    Copy-Item -LiteralPath $builtExe -Destination $output -Force
    New-Item -ItemType File -Path (Join-Path $repoRoot 'portable.flag') -Force | Out-Null
    Write-Host "Built $output"
}
finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
    Pop-Location
}
