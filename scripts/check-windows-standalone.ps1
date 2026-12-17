[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable)

$ErrorActionPreference = 'Stop'
$source = Get-Item -LiteralPath $Executable -Force
if ($source.PSIsContainer -or ($source.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'The standalone candidate must be a regular executable file.'
}
# DLLs needed by the Windows loader cannot be extracted by the EXE after launch.
# Windows' inbox Universal CRT (api-ms-win-crt-*) and system DLLs are expected.
$vswhere = Join-Path ([Environment]::GetEnvironmentVariable('ProgramFiles(x86)')) 'Microsoft Visual Studio\Installer\vswhere.exe'
if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) { throw 'Visual Studio tools are required for checking the PE imports.' }
$dumpbins = @(& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe')
if ($LASTEXITCODE -ne 0 -or !$dumpbins.Count) { throw 'Could not locate Visual Studio dumpbin.' }
$imports = @(& $dumpbins[0] /DEPENDENTS $source.FullName)
if ($LASTEXITCODE -ne 0 -or !($imports -match '^\s+kernel32\.dll\s*$')) {
    throw 'Could not read the standalone executable import table.'
}
$startupCrt = $imports -match '^\s+(?:msvcp|msvcr|vcruntime|vcomp|concrt|vccorlib)\d+[a-z0-9_]*\.dll\s*$'
if ($startupCrt) { throw "The EXE needs a separate VC runtime DLL before it can start: $($startupCrt.Trim() -join ', ')" }
# Keep receipts out of the verified EXE folder: --check-standalone requires a fresh root.
$probe = Join-Path ([IO.Path]::GetTempPath()) ("speech-standalone-" + [guid]::NewGuid().ToString('N'))
$exeDir = Join-Path $probe 'app'
New-Item -ItemType Directory -Path $probe | Out-Null
New-Item -ItemType Directory -Path $exeDir | Out-Null
$copy = Join-Path $exeDir 'speech-studio.exe'
[IO.File]::Copy($source.FullName, $copy)
$sha = (Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash
if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -cne $sha) {
    throw 'The standalone probe copy does not match the release artifact.'
}
$stdout = Join-Path $probe 'stdout.json'
$stderr = Join-Path $probe 'stderr.txt'
$process = Start-Process -FilePath $copy -ArgumentList '--check-standalone' -WindowStyle Hidden -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
if (!$process.WaitForExit(30000)) {
    $process.Kill()
    $process.WaitForExit()
    throw "Standalone probe did not exit within 30 seconds; receipt directory: $probe"
}
$receipt = Get-Content -Raw -LiteralPath $stdout | ConvertFrom-Json
if ($process.ExitCode -ne 0 -or $receipt.status -cne 'ok' -or
    $receipt.check -cne 'standalone-v1' -or $receipt.embedded_ui_verified -ne $true -or
    $receipt.embedded_crt_verified -ne 6 -or [string]::IsNullOrWhiteSpace($receipt.webview2_version)) {
    throw "Standalone release probe failed; receipt directory: $probe"
}
Write-Host "[OK] standalone artifact $sha, embedded UI, six DLLs, WebView2 $($receipt.webview2_version)"
