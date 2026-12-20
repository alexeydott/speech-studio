# Check the user-facing release gate, including an explicit supplied installation.
param([switch]$VerifyVendorArchive)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-crt.ps1')

$pin = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'windows-crt.psd1')
$runtime = Resolve-PinnedWindowsCrt
if ($runtime.Files.Count -ne 6) { throw 'Expected six pinned app-local DLLs.' }
if ($VerifyVendorArchive) {
    $vendor = Get-MicrosoftPinnedCrt $pin (Join-Path ([IO.Path]::GetTempPath()) 'SpeechStudio-build-msvc')
    if ($vendor.Files.Count -ne 6) { throw 'Microsoft archive fallback is incomplete.' }
}
$root = Join-Path ([IO.Path]::GetTempPath()) ('SpeechStudio-test-crt-' + [guid]::NewGuid().ToString('N'))
$models = Join-Path $root 'models'
$flat = Join-Path $models 'higgs-engine'
[void][IO.Directory]::CreateDirectory($flat)
try {
    foreach ($path in $runtime.Files) { Copy-Item -LiteralPath $path -Destination $flat }
    $staged = Resolve-PinnedWindowsCrt -ModelsSource $root
    if ($staged.Files.Count -ne 6) { throw 'Staged Redistributable set is incomplete.' }

    $file = Join-Path $flat 'MSVCP140.dll'
    $bytes = [IO.File]::ReadAllBytes($file)
    $bytes[$bytes.Length-1] = $bytes[$bytes.Length-1] -bxor 1
    [IO.File]::WriteAllBytes($file, $bytes)
    try {
        $null = Resolve-PinnedWindowsCrt -ModelsSource $root
        throw 'Accepted a changed, same-sized MSVCP140.dll.'
    } catch {
        if ($_.Exception.Message -notlike 'Pinned Redistributable SHA-256 mismatch: MSVCP140.dll*') { throw }
    }
    Write-Host "[OK] Six Microsoft DLLs match $($pin.Version); wrong bytes are rejected."
} finally {
    Assert-CrtPlainPath $flat
    foreach ($name in $pin.Files.Keys) { [IO.File]::Delete((Join-Path $flat $name)) }
    foreach ($dir in $flat, $models, $root) { [IO.Directory]::Delete($dir) }
}
