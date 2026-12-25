param(
    [Parameter(Mandatory)][string]$CLIBinary,
    [Parameter(Mandatory)][string]$CLIVersion,
    [Parameter(Mandatory)][string]$RuntimeDir,
    [Parameter(Mandatory)][string]$RuntimeVersion,
    [ValidateSet('stable', 'dev')][string]$Channel = 'dev',
    [ValidateSet('amd64', 'arm64')][string]$Arch = 'amd64',
    [string]$RuntimeMetadataPath = '',
    [string]$RuntimeReceiptPath = '',
    [string]$OutDir = ''
)
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $repoRoot 'dist\bootstrap' }
$target = if ($Arch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$rtExe = Join-Path $RuntimeDir 'rsrs-runtime.exe'
$coreManifestPath = Join-Path $RuntimeDir 'core-runtime.json'
if (-not (Test-Path -LiteralPath $CLIBinary)) { throw "Missing CLI binary: $CLIBinary" }
if (-not (Test-Path -LiteralPath $rtExe)) { throw "Missing Runtime binary: $rtExe" }
if (-not (Test-Path -LiteralPath $coreManifestPath)) { throw "Missing core-runtime.json in $RuntimeDir" }

if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
$outRuntime = Join-Path $OutDir 'runtime'
New-Item -ItemType Directory -Force -Path $outRuntime | Out-Null

$cliDest = Join-Path $OutDir 'rsrs.exe'
Copy-Item -LiteralPath $CLIBinary -Destination $cliDest -Force
Copy-Item -LiteralPath $rtExe -Destination (Join-Path $outRuntime 'rsrs-runtime.exe') -Force
Copy-Item -LiteralPath $coreManifestPath -Destination (Join-Path $outRuntime 'core-runtime.json') -Force

$coreManifest = Get-Content -LiteralPath $coreManifestPath -Raw | ConvertFrom-Json
foreach ($entry in $coreManifest.files) {
    $rel = ($entry.path -replace '/', '\')
    $srcFile = Join-Path $RuntimeDir $rel
    if (Test-Path -LiteralPath $srcFile -PathType Leaf) {
        $dstFile = Join-Path $outRuntime $rel
        $dstParent = Split-Path -Parent $dstFile
        if (-not (Test-Path -LiteralPath $dstParent)) { New-Item -ItemType Directory -Force -Path $dstParent | Out-Null }
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
    }
}

$cliHash = (Get-FileHash -LiteralPath $cliDest -Algorithm SHA256).Hash.ToLowerInvariant()
$rtHash = (Get-FileHash -LiteralPath (Join-Path $outRuntime 'rsrs-runtime.exe') -Algorithm SHA256).Hash.ToLowerInvariant()

$manifest = @{
    schema_version = 1
    target         = $target
    channel        = $Channel
    cli            = @{ version = $CLIVersion; sha256 = $cliHash }
    runtime        = @{ version = $RuntimeVersion; sha256 = $rtHash; min_cli = '0.4.0'; max_cli = '*' }
}
$manifestJson = ($manifest | ConvertTo-Json -Depth 4) + "`n"
$utf8NoBom = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText((Join-Path $OutDir 'bootstrap.json'), $manifestJson, $utf8NoBom)

$rtMetaDest = Join-Path $OutDir "runtime-build-$target.json"
$rtMetaSrc = Join-Path $RuntimeDir "runtime-build-$target.json"
if ($RuntimeMetadataPath) {
    Copy-Item -LiteralPath $RuntimeMetadataPath -Destination $rtMetaDest -Force
} elseif (Test-Path -LiteralPath $rtMetaSrc -PathType Leaf) {
    Copy-Item -LiteralPath $rtMetaSrc -Destination $rtMetaDest -Force
} elseif ($RuntimeReceiptPath) {
    $receipt = Get-Content -LiteralPath $RuntimeReceiptPath -Raw | ConvertFrom-Json
    $metaText = ($receipt.release.metadata_json -replace "`r`n", "`n")
    if (-not $metaText) { throw "No release.metadata_json found in $RuntimeReceiptPath" }
    [IO.File]::WriteAllText($rtMetaDest, $metaText, $utf8NoBom)
} else {
    $commit = (& git -C $repoRoot rev-parse HEAD).Trim()
    $filesList = @()
    Get-ChildItem -LiteralPath $outRuntime -Recurse -File | ForEach-Object {
        $relPath = $_.FullName.Substring($outRuntime.Length + 1) -replace '\\', '/'
        if ($relPath -eq 'rsrs-runtime.exe') { $relPath = "rsrs-runtime-$target.exe" }
        $filesList += @{
            path   = $relPath
            size   = [int64]$_.Length
            sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    }
    $metaObj = @{
        schema_version = 2
        runtime_version = $RuntimeVersion
        tag            = "v$RuntimeVersion"
        channel        = $Channel
        target_triple  = $target
        source_commit  = $commit
        archive_file   = "rsrs-runtime-$target.tar.gz"
        archive_sha256 = $rtHash
        binary_file    = "rsrs-runtime-$target.exe"
        binary_sha256  = $rtHash
        protocol_range = @{ minimum = 1; maximum = 1 }
        capabilities   = @{ business_executor = '1'; mcp_server = '1'; offline_keygen_handoff = '1' }
        files          = $filesList
    }
    $metaText = ($metaObj | ConvertTo-Json -Depth 6) -replace "`r`n", "`n"
    [IO.File]::WriteAllText($rtMetaDest, $metaText + "`n", $utf8NoBom)
}
Write-Output "Staged bootstrap payload at $OutDir ($target, cli=$CLIVersion, runtime=$RuntimeVersion)"
