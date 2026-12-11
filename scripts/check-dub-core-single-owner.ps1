$ErrorActionPreference = "Stop"

function Assert-SingleDubCoreOwner([string]$rootPackage, [string]$manifestPath) {
    $arguments = @("tree", "--color", "never")
    if ($manifestPath) { $arguments += @("--manifest-path", $manifestPath) }
    $arguments += @("-p", $rootPackage, "--locked", "--prefix", "none", "--format", "{p}")
    $tree = & cargo @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tree failed for $rootPackage with exit code $LASTEXITCODE"
    }
    $plainTree = $tree | ForEach-Object { $_ -replace '\x1B\[[0-?]*[ -/]*[@-~]', '' }
    $corePackages = @($plainTree | Where-Object { $_ -match '^dub-core v' } | ForEach-Object { $_ -replace '\s+\(\*\)$', '' } | Sort-Object -Unique)
    if ($corePackages.Count -ne 1) {
        throw "$rootPackage resolves $($corePackages.Count) dub-core packages ($($corePackages -join ', ')); runtime consumers must share one ONNX environment owner"
    }
    Write-Host "$rootPackage resolves exactly one dub-core package: $($corePackages[0])"
}

Assert-SingleDubCoreOwner "speech-server" ""
Assert-SingleDubCoreOwner "speech-studio-desktop" "desktop/src-tauri/Cargo.toml"