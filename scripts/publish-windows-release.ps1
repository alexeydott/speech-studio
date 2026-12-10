[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)

$ErrorActionPreference = 'Stop'
$repo = $env:GITHUB_REPOSITORY
if ($repo -ne 'alexeydott/speech-studio') { throw 'Run this publisher in alexeydott/speech-studio.' }
if ($env:GITHUB_SHA -notmatch '^[a-f0-9]{40}$') { throw 'The build revision is missing or invalid.' }
$commit = git rev-parse "${env:GITHUB_SHA}^{commit}"
if ($LASTEXITCODE -ne 0 -or (git rev-parse HEAD) -ne $commit) { throw 'The checkout does not match the build commit.' }

function Invoke-GitHub {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "GitHub CLI command '$($args[0])' failed." }
    $output
}

$manifestPath = Join-Path $Directory 'latest.json'
$manifest = Get-Content -Raw -Encoding UTF8 -LiteralPath $manifestPath | ConvertFrom-Json
$version = [System.Management.Automation.SemanticVersion]::new($manifest.version)
$config = Get-Content -Raw -Encoding UTF8 -LiteralPath desktop/src-tauri/tauri.conf.json | ConvertFrom-Json
if ($manifest.version -ne $config.version) { throw 'The artifact version does not match the checkout.' }
$tag = "v$version"
if ($env:GITHUB_EVENT_NAME -eq 'push' -and $env:GITHUB_REF -cne "refs/tags/$tag") { throw 'The build revision is tagged with a different version.' }
$installer = $manifest.platforms.'windows-x86_64-nsis'
$fallback = $manifest.platforms.'windows-x86_64'
$name = [IO.Path]::GetFileName(([uri]$installer.url).AbsolutePath)
if ($name -notmatch '^[0-9A-Za-z_.-]+_x64-setup\.exe$' -or $installer.url -ne "https://github.com/$repo/releases/download/$tag/$name") {
    throw 'The updater manifest points outside this version of the fork.'
}
$signature = (Get-Content -Raw -LiteralPath (Join-Path $Directory "$name.sig")).Trim()
if (!$signature -or $installer.signature -cne $signature -or $fallback.signature -cne $signature -or $fallback.url -cne $installer.url) {
    throw 'The updater manifest does not match the signed installer.'
}

$files = @('speech-studio.exe', $name, "$name.sig", "Speech-Studio-$version-portable-windows-x64.zip", 'latest.json', 'SHA256SUMS.txt')
$paths = @($files | ForEach-Object { (Resolve-Path -LiteralPath (Join-Path $Directory $_)).Path })
$feedRef = 'refs/heads/windows-updates'
$feedCommit = Invoke-GitHub api "repos/$repo/git/matching-refs/heads/windows-updates" --jq '.[] | select(.ref=="refs/heads/windows-updates") | .object.sha'
$oldBlob = if ($feedCommit) {
    Invoke-GitHub api "repos/$repo/git/trees/$feedCommit" --jq '.tree[] | select(.path=="latest.json" and .type=="blob") | .sha'
}
if ($oldBlob) {
    $oldBase64 = Invoke-GitHub api "repos/$repo/git/blobs/$oldBlob" --jq '.content'
    $old = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(($oldBase64 -join ''))) | ConvertFrom-Json
    if ([System.Management.Automation.SemanticVersion]::new($old.version) -gt $version) {
        throw "The Windows update feed already offers $($old.version)."
    }
}

$tags = @(git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}")
if ($LASTEXITCODE -ne 0) { throw 'Cannot check the release tag.' }
if ($tags.Count -and (($tags[-1] -split '\s+')[0] -ne $commit)) { throw "$tag already points to a different commit." }
$release = Invoke-GitHub api --paginate "repos/$repo/releases" --jq ".[] | select(.tag_name == $(ConvertTo-Json $tag -Compress))"
if (!$release) {
    $notesPath = Join-Path $env:RUNNER_TEMP 'speech-studio-release-notes.md'
    [IO.File]::WriteAllText($notesPath, $manifest.notes)
    $flags = if ($version.PreReleaseLabel) { @('--prerelease', '--latest=false') } else { @('--latest') }
    Invoke-GitHub release create $tag @paths --repo $repo --target $commit --title "Speech Studio $version" --notes-file $notesPath @flags
}
$published = Invoke-GitHub api "repos/$repo/releases/tags/$tag" | ConvertFrom-Json
if ($published.draft) { throw "$tag is still a draft." }
$tags = @(git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}")
if ($LASTEXITCODE -ne 0 -or !$tags.Count -or (($tags[-1] -split '\s+')[0] -ne $commit)) {
    throw "The published tag $tag does not point to the build commit."
}
foreach ($path in $paths) {
    $file = Get-Item -LiteralPath $path
    $asset = $published.assets | Where-Object name -CEQ $file.Name
    $digest = 'sha256:' + (Get-FileHash -LiteralPath $path).Hash.ToLowerInvariant()
    if (!$asset -or $asset.digest -ne $digest) { throw "Published asset does not match this build: $($file.Name)." }
}

if (!$feedCommit) {
    @{
        ref = $feedRef
        sha = $commit
    } | ConvertTo-Json -Compress | gh api --method POST "repos/$repo/git/refs" --input - | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the Windows update branch.' }
}

$request = @{
    branch = 'windows-updates'
    message = "Publish Windows update metadata for $tag"
    content = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $manifestPath).Path))
}
if ($oldBlob) { $request.sha = $oldBlob }
$request | ConvertTo-Json -Compress | gh api --method PUT "repos/$repo/contents/latest.json" --input - | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'The release is published but the Windows update feed could not be advanced.' }
Write-Host "Published $tag and advanced the Windows update feed."
