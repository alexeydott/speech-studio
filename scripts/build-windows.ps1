[CmdletBinding()]
param([switch]$Standalone, [string]$OutputPath)

$ErrorActionPreference = 'Stop'

function Find-StandaloneRuntime {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        throw 'Standalone Windows requires a licensed Visual Studio installation with official x64 VC Redistributable files.'
    }
    $installations = & $vswhere -all -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0) { throw 'Could not locate the official Visual Studio SDK packaging source.' }
    $candidates = foreach ($install in $installations) {
        $redist = Join-Path $install 'VC\Redist\MSVC'
        if (Test-Path -LiteralPath $redist -PathType Container) {
            Get-ChildItem -LiteralPath $redist -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+(\.\d+)?$'
        }
    }
    $names = @('MSVCP140.dll','MSVCP140_1.dll','MSVCP140_ATOMIC_WAIT.dll','VCRUNTIME140.dll','VCRUNTIME140_1.dll','VCOMP140.DLL')
    foreach ($version in $candidates | Sort-Object { [version]$_.Name } -Descending) {
        $arch = Join-Path $version.FullName 'x64'
        if (!(Test-Path -LiteralPath $arch -PathType Container)) { continue }
        foreach ($crt in Get-ChildItem -LiteralPath $arch -Directory -Filter 'Microsoft.VC*.CRT') {
            $omp = Join-Path $arch ($crt.Name -replace '\.CRT$', '.OpenMP')
            $files = foreach($n in $names) {
                Join-Path $(if ($n -eq 'VCOMP140.DLL') { $omp } else { $crt.FullName }) $n
            }
            if (@($files | Where-Object {-not (Test-Path -LiteralPath $_ -PathType Leaf)}).Count) { continue }
            $versions = foreach ($path in $files) {
                $file = Get-Item -LiteralPath $path
                for ($part = $file; $part; $part = $(if ($part -is [IO.FileInfo]) {$part.Directory} else {$part.Parent})) {
                    if ($part.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected reparse point in official Redistributable source: $($part.FullName)" }
                }
                $sig = Get-AuthenticodeSignature -LiteralPath $path
                if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch '(?:^|, )O=Microsoft Corporation(?:,|$)'){
                    throw "Redistributable signature could not be verified: $path"
                }
                $file.VersionInfo.FileVersion
            }
            if (@($versions | Sort-Object -Unique).Count -ne 1) { throw 'The official CRT and OpenMP files do not have a common version.' }
            Write-Host "Standalone x64 Redistributable $($versions[0])"
            return @{ CRT = $crt.FullName; OMP = $omp }
        }
    }
    throw 'No complete official x64 Redistributable set in Visual Studio; MSVCP140_ATOMIC_WAIT.dll is required.'
}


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
        $runtime = Find-StandaloneRuntime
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
