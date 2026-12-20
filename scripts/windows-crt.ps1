# Shared by the official installer, portable ZIP and single-file EXE build.
function Assert-CrtPlainPath([string]$Path) {
    $part = Get-Item -Force -LiteralPath $Path -ErrorAction Stop
    while ($part) {
        if ($part.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected reparse point in Redistributable source: $($part.FullName)"
        }
        $part = if ($part -is [IO.FileInfo]) { $part.Directory } else { $part.Parent }
    }
}

function Get-VerifiedCrtSet($Pin, [string]$CRT, [string]$OMP) {
    $files = foreach ($name in $Pin.Files.Keys | Sort-Object) {
        $dir = if ($name -eq 'VCOMP140.DLL') { $OMP } else { $CRT }
        $file = Join-Path $dir $name
        Assert-CrtPlainPath $file
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Pin.Files[$name]) {
            throw "Pinned Redistributable SHA-256 mismatch: $name (expected $($Pin.Version))."
        }
        $sig = Get-AuthenticodeSignature -LiteralPath $file
        if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch '(?:^|, )O=Microsoft Corporation(?:,|$)') {
            throw "Cannot verify the Microsoft signature on $name."
        }
        if ((Get-Item -LiteralPath $file).VersionInfo.FileVersion -ne $Pin.Version) {
            throw "Pinned Redistributable version mismatch: $name."
        }
        $file
    }
    return @{ CRT = $CRT; OMP = $OMP; Files = @($files) }
}

# A fixed Microsoft VS installer package is the fallback when a licensed build host
# has a different redist installed. Never install the VSIX; read only the six REDIST files.
function Get-MicrosoftPinnedCrt($Pin, [string]$CacheDirectory) {
    [void][IO.Directory]::CreateDirectory($CacheDirectory)
    Assert-CrtPlainPath $CacheDirectory
    $cache = Join-Path $CacheDirectory $Pin.Sha256
    if (-not [IO.Directory]::Exists($cache)) {
        $stage = Join-Path $CacheDirectory ([guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($stage)
        try {
            $pkg = Join-Path $stage 'redist.vsix'
            Invoke-WebRequest -UseBasicParsing -Uri $Pin.Source -OutFile $pkg -ErrorAction Stop
            if ((Get-Item -LiteralPath $pkg).Length -ne $Pin.Size -or
                (Get-FileHash -LiteralPath $pkg -Algorithm SHA256).Hash -ne $Pin.Sha256) {
                throw 'Microsoft Redistributable package size/SHA-256 mismatch.'
            }
            Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
            $zip = [IO.Compression.ZipFile]::OpenRead($pkg)
            try {
                foreach ($name in $Pin.Files.Keys) {
                    $dir = if ($name -eq 'VCOMP140.DLL') { $Pin.OmpDir } else { $Pin.CrtDir }
                    $entry = $zip.GetEntry("Contents/$($Pin.Layout)/$dir/$($name.ToLowerInvariant())")
                    if (!$entry) { throw "Missing pinned Microsoft Redistributable member: $name" }
                    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stage $name), $false)
                }
            } finally { $zip.Dispose() }
            [IO.File]::Delete($pkg)
            $null = Get-VerifiedCrtSet $Pin $stage $stage
            try { [IO.Directory]::Move($stage, $cache) }
            catch [IO.IOException] { if (-not [IO.Directory]::Exists($cache)) { throw } }
        } finally {
            # The temporary directory contains only known single files. Never traverse a user tree.
            if ([IO.Directory]::Exists($stage)) {
                Assert-CrtPlainPath $stage
                foreach ($name in @($Pin.Files.Keys) + @('redist.vsix')) {
                    [IO.File]::Delete((Join-Path $stage $name))
                }
                [IO.Directory]::Delete($stage)
            }
        }
    }
    return Get-VerifiedCrtSet $Pin $cache $cache
}

function Resolve-PinnedWindowsCrt([string]$ModelsSource) {
    $pin = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'windows-crt.psd1')
    if ($ModelsSource) {
        $flat = Join-Path $ModelsSource 'models/higgs-engine'
        return Get-VerifiedCrtSet $pin $flat $flat
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) { throw 'A licensed Visual Studio C++ build installation is required.' }
    $installations = @(& $vswhere -all -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    if ($LASTEXITCODE -ne 0 -or !$installations.Count) { throw 'No Visual Studio C++ build installation found.' }
    foreach ($install in $installations) {
        $layout = Join-Path $install $pin.Layout
        $crt = Join-Path $layout $pin.CrtDir
        $omp = Join-Path $layout $pin.OmpDir
        if ((Test-Path -LiteralPath $crt -PathType Container) -and (Test-Path -LiteralPath $omp -PathType Container)) {
            return Get-VerifiedCrtSet $pin $crt $omp
        }
    }
    return Get-MicrosoftPinnedCrt $pin (Join-Path ([IO.Path]::GetTempPath()) 'SpeechStudio-build-msvc')
}
