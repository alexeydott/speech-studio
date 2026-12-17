[CmdletBinding()]
param(
    # Free-text release notes for latest.json (shown by the updater).
    [string]$ReleaseNotes = "",
    # An installation whose models\higgs-engine contains the bundled VC++ runtime.
    [string]$ModelsSource = "",
    # Check the inputs (version, key, bundled files, tools) and print the plan; build nothing.
    [switch]$DryRun,
    # Run the test gate, build the frontend and stage the bundle, then stop before `tauri build`.
    [switch]$StopAfterStaging
)

$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$desktopRoot = Join-Path $repoRoot 'desktop'
$tauriRoot = Join-Path $desktopRoot 'src-tauri'
$frontendRoot = Join-Path $repoRoot 'frontend'
$stagingRoot = Join-Path $tauriRoot 'staging'
$bundleConfigPath = Join-Path $tauriRoot 'tauri.bundle.conf.json'

$whereTheKeyIs = @'
The updater signing key is read from the environment:
  TAURI_SIGNING_PRIVATE_KEY           the key itself (or its path)
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD  its password
When they are not set, %USERPROFILE%\.tauri\speech-studio-fork-updater.key and, beside it,
speech-studio-fork-updater.key.password are used; SPEECH_STUDIO_KEY_FILE overrides that path.
The public half must match plugins.updater.pubkey in desktop/src-tauri/tauri.windows.conf.json,
or every update is rejected. The key and its password never go into the repository.
'@

function Fail([string]$message) { throw $message }

function Invoke-Step([string]$name, [scriptblock]$command) {
    Write-Host "[STEP] $name"
    # Native tools write progress to stderr; under Stop that would abort a healthy build.
    # The exit code is the verdict.
    $ErrorActionPreference = 'Continue'
    & $command
    if ($LASTEXITCODE -ne 0) { Fail "$name failed with exit code $LASTEXITCODE" }
}

function Copy-Required([string]$from, [string]$to) {
    if (-not (Test-Path -LiteralPath $from)) { Fail "bundled file is missing: $from" }
    Copy-Item -LiteralPath $from -Destination $to -Force
}

function Clear-BuildDirectory([string]$path) {
    $absolute = [IO.Path]::GetFullPath($path)
    if (!$absolute.StartsWith("$repoRoot\", [StringComparison]::OrdinalIgnoreCase)) { Fail "build path is outside $repoRoot" }
    if (Test-Path -LiteralPath $absolute) {
        $item = Get-Item -LiteralPath $absolute -Force
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { Fail "build path is a reparse point: $absolute" }
        Remove-Item -LiteralPath $absolute -Recurse -Force
    }
}

function Get-ReleaseRuntime {
    $source = if ($ModelsSource) { $ModelsSource } else { $repoRoot }
    $existing = Join-Path $source 'models\higgs-engine'
    $missing = @($bundledRuntime | Where-Object { !(Test-Path -LiteralPath (Join-Path $existing $_) -PathType Leaf) })
    if (!$missing.Count) { return $bundledRuntime | ForEach-Object { Join-Path $existing $_ } }
    if ($ModelsSource) { Fail ("VC++ runtime is incomplete in $existing. Missing: " + ($missing -join ', ')) }

    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere)) { Fail 'Install the Visual Studio C++ build tools or pass -ModelsSource.' }
    $vsPath = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or !$vsPath) { Fail 'Visual Studio C++ build tools were not found.' }
    $redist = Join-Path $vsPath 'VC\Redist\MSVC'
    $versions = Get-ChildItem -LiteralPath $redist -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+(\.\d+)?$' |
        Sort-Object { [version]$_.Name } -Descending
    foreach ($versionDir in $versions) {
        $arch = Join-Path $versionDir.FullName 'x64'
        if (!(Test-Path -LiteralPath $arch -PathType Container)) { continue }
        foreach ($crt in Get-ChildItem -LiteralPath $arch -Directory -Filter 'Microsoft.VC*.CRT') {
            $openMp = Join-Path $arch ($crt.Name -replace '\.CRT$', '.OpenMP')
            $files = @($bundledRuntime | ForEach-Object {
                Join-Path $(if ($_ -eq 'VCOMP140.DLL') { $openMp } else { $crt.FullName }) $_
            })
            if (!@($files | Where-Object { !(Test-Path -LiteralPath $_ -PathType Leaf) }).Count) { return $files }
        }
    }
    Fail "No complete x64 VC++ runtime found in $redist."
}

$tauriConf = Get-Content -Raw -Encoding UTF8 (Join-Path $tauriRoot 'tauri.conf.json') | ConvertFrom-Json
$windowsConf = Get-Content -Raw -Encoding UTF8 (Join-Path $tauriRoot 'tauri.windows.conf.json') | ConvertFrom-Json
$Version = $tauriConf.version
if ($Version -notmatch '^\d+\.\d+\.\d+([\-+][0-9A-Za-z.-]+)?$') { Fail "version in tauri.conf.json is not semver: '$Version'" }
$cargoToml = Get-Content -Raw -Encoding UTF8 (Join-Path $tauriRoot 'Cargo.toml')
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') { Fail 'desktop/src-tauri/Cargo.toml has no package version' }
if ($Matches[1] -ne $Version) { Fail "desktop/src-tauri/Cargo.toml says $($Matches[1]) but tauri.conf.json says $Version; bump both" }
$binaryName = $windowsConf.mainBinaryName
if ([string]::IsNullOrWhiteSpace($binaryName)) { Fail 'mainBinaryName is missing in tauri.conf.json' }
$pubkey = $windowsConf.plugins.updater.pubkey
$endpoint = @($windowsConf.plugins.updater.endpoints)[0]
if ($endpoint -notmatch '^https://raw\.githubusercontent\.com/([\w.-]+/[\w.-]+)/windows-updates/latest\.json$') {
    Fail "unexpected Windows updater endpoint: $endpoint"
}
$downloadBase = "https://github.com/$($Matches[1])/releases/download/v$Version"

if (-not (Test-Path $bundleConfigPath)) { Fail "missing $bundleConfigPath" }

$releaseDir = Join-Path $repoRoot "release\$Version"
$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $tauriRoot 'target' }
$releaseTarget = Join-Path $targetRoot 'x86_64-pc-windows-msvc\release'
$bundleRoot = Join-Path $releaseTarget 'bundle'

$bundledRuntime = 'MSVCP140.dll', 'MSVCP140_1.dll', 'MSVCP140_ATOMIC_WAIT.dll', 'VCOMP140.DLL', 'VCRUNTIME140.dll', 'VCRUNTIME140_1.dll'

$runtimePaths = @(Get-ReleaseRuntime)

# Key: environment first, then the key file beside the user's Tauri settings.
$keyFile = if ($env:SPEECH_STUDIO_KEY_FILE) { $env:SPEECH_STUDIO_KEY_FILE } else { Join-Path $env:USERPROFILE '.tauri\speech-studio-fork-updater.key' }
if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY) -and (Test-Path $keyFile)) {
    $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -Raw $keyFile).Trim()
}
if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) -and (Test-Path "$keyFile.password")) {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content -Raw "$keyFile.password").Trim()
}
if (Test-Path "$keyFile.pub") {
    if ((Get-Content -Raw "$keyFile.pub").Trim() -ne $pubkey) {
        Fail "$keyFile.pub does not match plugins.updater.pubkey in tauri.windows.conf.json."
    }
}
$keyProblem = $null
if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) {
    $keyProblem = 'TAURI_SIGNING_PRIVATE_KEY is empty.'
}
else {
    # Without a password an encrypted key does not fail, it hangs: Tauri asks on stdin and the
    # build sits in silence after the installers are already on disk.
    $decodedKey = try { [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($env:TAURI_SIGNING_PRIVATE_KEY)) } catch { $env:TAURI_SIGNING_PRIVATE_KEY }
    if ($decodedKey -match 'encrypted secret key' -and [string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD)) {
        $keyProblem = 'the signing key is encrypted and TAURI_SIGNING_PRIVATE_KEY_PASSWORD is empty.'
    }
}

Write-Host "[INFO] version $Version, binary $binaryName.exe, release dir $releaseDir"
Write-Host "[INFO] bundled VC++ runtime from $(Split-Path -Parent $runtimePaths[0])"
if ($keyProblem) {
    if ($DryRun -or $StopAfterStaging) { Write-Host "[WARN] $keyProblem`n$whereTheKeyIs" }
    else { Fail "$keyProblem`n`n$whereTheKeyIs" }
}
else {
    Write-Host '[OK] signing key is available'
}

$frontendScripts = (Get-Content -Raw -Encoding UTF8 (Join-Path $frontendRoot 'package.json') | ConvertFrom-Json).scripts
$frontendHasTests = $null -ne $frontendScripts.PSObject.Properties['test']

if ($DryRun) {
    Write-Host ('[PLAN] frontend: npm ci (if node_modules is missing)' + $(if ($frontendHasTests) { ', npm run test' } else { ' (no test script)' }) + ', npm run build')
    Write-Host '[PLAN] cargo test --workspace'
    Write-Host '[PLAN] cargo test --manifest-path desktop/src-tauri/Cargo.toml'
    Write-Host "[PLAN] stage into $stagingRoot"
    Write-Host "[PLAN] tauri build --config $bundleConfigPath (NSIS, signed)"
    Write-Host "[PLAN] build and check a separate single-file EXE with the embedded UI and VC++ runtime"
    Write-Host "[PLAN] release\${Version}: speech-studio.exe, setup.exe (+.sig), portable zip, latest.json, SHA256SUMS.txt"
    Write-Host '[OK] dry run finished, nothing was built'
    return
}

foreach ($name in $binaryName, 'speech-studio-desktop') {
    $running = Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($targetRoot, [StringComparison]::OrdinalIgnoreCase) }
    if ($running) { Fail "$name.exe is running from $targetRoot and would keep the linker from replacing it; close it first." }
}

Push-Location $repoRoot
try {
    # The frontend comes first: the desktop shell embeds frontend/dist at compile time (tauri-codegen
    # refuses to build without it), and dist is not in git.
    if (-not (Test-Path (Join-Path $frontendRoot 'node_modules'))) {
        Invoke-Step 'frontend npm ci' { npm --prefix $frontendRoot ci }
    }
    if ($frontendHasTests) {
        Invoke-Step 'frontend tests' { npm --prefix $frontendRoot run test }
    }
    Invoke-Step 'frontend build' { npm --prefix $frontendRoot run build }
    Invoke-Step 'cargo test --workspace' { cargo test --workspace --locked }
    Invoke-Step 'cargo test (desktop shell)' { cargo test --locked --manifest-path (Join-Path $tauriRoot 'Cargo.toml') }

    Clear-BuildDirectory $stagingRoot
    $stagedHiggs = Join-Path $stagingRoot 'models\higgs-engine'
    New-Item -ItemType Directory -Force -Path $stagedHiggs | Out-Null
    # The server is compiled into the desktop executable: no speech-server.exe goes into the bundle.
    Copy-Item -LiteralPath (Join-Path $frontendRoot 'dist') -Destination (Join-Path $stagingRoot 'frontend\dist') -Recurse
    foreach ($file in $runtimePaths) { Copy-Required $file $stagedHiggs }
    Write-Host "[OK] bundle staged in $stagingRoot"
    $env:SPEECH_RELEASE_STAGING = $stagingRoot
    try {
        $manifestTest = 'tests::the_release_staging_carries_every_bundled_file'
        $listed = cargo test --locked -p speech-setup --lib $manifestTest -- --exact --ignored --list
        if ($LASTEXITCODE -ne 0 -or $listed -notcontains ("${manifestTest}: test")) {
            Fail "The release bundle validation test is missing: $manifestTest"
        }
        Invoke-Step 'bundle check against the manifest' { cargo test --locked -p speech-setup --lib $manifestTest -- --exact --ignored }
    }
    finally {
        Remove-Item Env:SPEECH_RELEASE_STAGING
    }

    if ($StopAfterStaging) {
        Write-Host '[OK] stopped after staging'
        return
    }

    if (-not (Test-Path (Join-Path $desktopRoot 'node_modules'))) {
        Invoke-Step 'desktop npm ci' { npm --prefix $desktopRoot ci }
    }
    Push-Location $desktopRoot
    try {
        Invoke-Step 'tauri build' { npm run bundle -- --target x86_64-pc-windows-msvc -- --locked }
    }
    finally {
        Pop-Location
    }

    New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null

    # Exact version in the filter: a bundle folder keeps installers of earlier builds.
    $nsisInstaller = Get-ChildItem -Recurse -File (Join-Path $bundleRoot 'nsis') -Filter "*_$($Version)_x64-setup.exe" | Select-Object -First 1
    if (-not $nsisInstaller) { Fail "the NSIS installer for $Version is missing in $bundleRoot" }

    # GitHub replaces spaces in asset names with dots; the manifest must name the asset as it is served.
    $signaturePath = "$($nsisInstaller.FullName).sig"
    if (-not (Test-Path $signaturePath)) { Fail "the updater signature is missing: $signaturePath" }
    $installerName = $nsisInstaller.Name -replace ' ', '.'
    Copy-Item $nsisInstaller.FullName (Join-Path $releaseDir $installerName) -Force
    Copy-Item $signaturePath (Join-Path $releaseDir "$installerName.sig") -Force
    $installerSignature = (Get-Content -Raw $signaturePath).Trim()
    Invoke-Step 'verify signed Windows updater payload' {
        cargo run --locked -p speech-server --example verify-windows-updater -- (Join-Path $releaseDir $installerName) (Join-Path $releaseDir "$installerName.sig")
    }

    # Portable: the executable, the bundle beside it, and the marker that makes the copy portable.
    $builtExe = Join-Path $releaseTarget "$binaryName.exe"
    if (-not (Test-Path $builtExe)) { Fail "the built executable is missing: $builtExe" }
    $standaloneExe = Join-Path $releaseDir "$binaryName.exe"
    $portableRoot = Join-Path $releaseDir "Speech-Studio-$Version-portable"
    Clear-BuildDirectory $portableRoot
    New-Item -ItemType Directory -Force -Path $portableRoot | Out-Null
    Copy-Item $builtExe (Join-Path $portableRoot "$binaryName.exe") -Force
    Get-ChildItem -LiteralPath $stagingRoot | Copy-Item -Destination $portableRoot -Recurse -Force
    New-Item -ItemType File -Path (Join-Path $portableRoot 'portable.flag') -Force | Out-Null
    $portableZip = Join-Path $releaseDir "Speech-Studio-$Version-portable-windows-x64.zip"
    if (Test-Path $portableZip) { Remove-Item -Force $portableZip }
    # Windows PowerShell 5.1 (Compress-Archive and ZipFile.CreateFromDirectory) writes backslashes
    # into entry names; other unzip tools then extract flat files named "frontend\dist\index.html".
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::Open($portableZip, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        $prefixLength = (Resolve-Path -LiteralPath $portableRoot).Path.TrimEnd('\').Length + 1
        Get-ChildItem -LiteralPath $portableRoot -Recurse -File | ForEach-Object {
            $entryName = $_.FullName.Substring($prefixLength).Replace('\', '/')
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $entryName, [System.IO.Compression.CompressionLevel]::Optimal)
        }
    }
    finally {
        $zip.Dispose()
    }
    Clear-BuildDirectory $portableRoot

    # Keep the original bundle/ZIP binary above. Only the single-file artifact is
    # built with the standalone payload; installer/updater behavior stays unchanged.
    & (Join-Path $PSScriptRoot 'build-windows.ps1') -Standalone -OutputPath $standaloneExe
    & (Join-Path $PSScriptRoot 'check-windows-standalone.ps1') -Executable $standaloneExe

    $latest = [ordered]@{
        version = $Version
        notes = $ReleaseNotes
        pub_date = (Get-Date).ToUniversalTime().ToString('o')
        platforms = [ordered]@{
            'windows-x86_64' = [ordered]@{
                signature = $installerSignature
                url = "$downloadBase/$installerName"
            }
            'windows-x86_64-nsis' = [ordered]@{
                signature = $installerSignature
                url = "$downloadBase/$installerName"
            }
        }
    }
    # A byte-order mark in front of the JSON makes the updater reject it.
    [System.IO.File]::WriteAllText(
        (Join-Path $releaseDir 'latest.json'),
        ($latest | ConvertTo-Json -Depth 8),
        (New-Object System.Text.UTF8Encoding($false))
    )
    $sums = foreach ($file in $standaloneExe, (Join-Path $releaseDir $installerName), (Join-Path $releaseDir "$installerName.sig"), $portableZip, (Join-Path $releaseDir 'latest.json')) {
        "$((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash.ToLowerInvariant()) *$(Split-Path -Leaf $file)"
    }
    [System.IO.File]::WriteAllText((Join-Path $releaseDir 'SHA256SUMS.txt'), (($sums -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))
    Get-ChildItem $releaseDir -File | Select-Object Name, Length | Format-Table | Out-Host
    Write-Host "[OK] Windows release $Version is in $releaseDir"
}
finally {
    Pop-Location
}
