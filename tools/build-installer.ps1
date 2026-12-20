param(
    [string]$NsisCompiler,
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$version = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'version.json') -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid package version' }
$dist = Join-Path $root 'dist'
$cache = Join-Path $dist 'installer-tools'
$payload = Join-Path $dist ('payload-' + [Guid]::NewGuid().ToString('N'))
# Leftovers from interrupted earlier runs.
Get-ChildItem -LiteralPath $dist -Directory -Filter 'payload-*' -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $cache, $payload | Out-Null
if (-not $SkipBuild) { & (Join-Path $root 'host\build.ps1') }

if (-not $NsisCompiler) {
    $nsisArchive = Join-Path $cache 'nsis-3.13.zip'
    $NsisCompiler = Join-Path $cache 'nsis-3.13\makensis.exe'
    if (-not (Test-Path -LiteralPath $NsisCompiler)) {
        Invoke-WebRequest 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip' -OutFile $nsisArchive -UseBasicParsing
        if ((Get-FileHash -LiteralPath $nsisArchive -Algorithm SHA256).Hash -ne 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8') { throw 'NSIS archive checksum mismatch' }
        Expand-Archive -LiteralPath $nsisArchive -DestinationPath $cache -Force
    }
}
if (-not (Test-Path -LiteralPath $NsisCompiler)) { throw 'NSIS compiler missing' }
$NsisCompiler = [IO.Path]::GetFullPath($NsisCompiler)

function Get-RelativeFiles([string]$baseDir, [string[]]$patterns) {
    $out = New-Object System.Collections.Generic.List[string]
    if (-not (Test-Path -LiteralPath $baseDir)) { return $out }
    $baseFull = [IO.Path]::GetFullPath($baseDir)
    $rootFull = [IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
    foreach ($f in (Get-ChildItem -LiteralPath $baseFull -Recurse -File)) {
        $rel = $f.FullName.Substring($rootFull.Length)
        foreach ($pat in $patterns) {
            if ($f.Name -like $pat) {
                $out.Add($rel)
                break
            }
        }
    }
    return $out
}

# Explicit source allowlist keeps private working files out of the GPL source archive.
$sources = New-Object System.Collections.Generic.List[string]
foreach ($f in @('.gitattributes', '.gitignore', 'AGENTS.md', 'LICENSE', 'NOTICE', 'README.md', 'SECURITY.md', 'THIRD_PARTY_NOTICES.md', 'TRADEMARKS.md',
    'host\DesklandPreview.ico', 'host\README.md', 'host\app.manifest', 'host\build.ps1', 'host\inspect.ps1',
    'native\diyardesk-gl\Cargo.toml', 'native\diyardesk-win\Cargo.toml', 'native\diyardesk-win\build.rs',
    'tools\build-installer.ps1', 'tools\installer.nsi', 'tools\test-installer.ps1', 'tools\version.json')) {
    if (Test-Path -LiteralPath (Join-Path $root $f)) { $sources.Add($f) }
}
if (Test-Path -LiteralPath (Join-Path $root 'native\diyardesk-gl\Cargo.lock')) {
    $sources.Add('native\diyardesk-gl\Cargo.lock')
}
if (Test-Path -LiteralPath (Join-Path $root 'native\diyardesk-win\Cargo.lock')) {
    $sources.Add('native\diyardesk-win\Cargo.lock')
}
# Every file under the crates' src/ and tests/ is needed to rebuild (include_str!/include_bytes!
# pull in cases.jsonl, artwork.jpg, ...), so the source archive takes them all.
foreach ($dir in @('native\diyardesk-gl\src', 'native\diyardesk-gl\tests', 'native\diyardesk-win\src', 'native\diyardesk-win\tests')) {
    foreach ($f in (Get-RelativeFiles (Join-Path $root $dir) @('*'))) {
        if ($f -notmatch '\.DS_Store$') { $sources.Add($f) }
    }
}

$resourceFiles = New-Object System.Collections.Generic.List[string]
foreach ($f in (Get-RelativeFiles (Join-Path $root 'resources') @('*'))) {
    if ($f -notmatch '\.DS_Store$') {
        $resourceFiles.Add($f)
        $sources.Add($f)
    }
}

$themes = (Get-Content -LiteralPath (Join-Path $root 'resources\themes.json') -Raw -Encoding UTF8 | ConvertFrom-Json).themes
$ready = @($themes | Where-Object { $_.status -eq 'ready' })
if ($ready.Count -lt 2) {
    throw 'Expected at least two usable themes'
}
foreach ($theme in $themes) {
    $match = [regex]::Match([string]$theme.thumb, 'url\(thumbs/([^\)?]+)')
    if ($match.Success) {
        $thumbName = [uri]::UnescapeDataString($match.Groups[1].Value)
        if ($thumbName -notmatch '^[^\\/]+\.webp$') { throw 'Unexpected thumbnail path: ' + $thumbName }
        $thumbPath = Join-Path $root ('resources\thumbs\' + $thumbName)
        if (-not (Test-Path -LiteralPath $thumbPath)) { throw 'Missing thumbnail file: ' + $thumbName }
    } elseif (-not ([string]$theme.thumb)) {
        throw 'Missing thumbnail: ' + $theme.id
    }
}

$sourceStage = Join-Path $payload 'source-stage'
foreach ($file in ($sources | Select-Object -Unique)) {
    $target = Join-Path $sourceStage $file
    New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $target
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($sourceStage, (Join-Path $payload 'DiyarDesk-source.zip'))

# Only program data is installed. The accompanying ZIP contains the exact corresponding source.
$runtimeFiles = @('host\bin\DiyarDesk.exe', 'host\bin\DesklandPreview.ico')
foreach ($rf in $runtimeFiles) {
    if (-not (Test-Path -LiteralPath (Join-Path $root $rf))) {
        throw "Required runtime binary missing: $rf"
    }
}
$installFiles = @('LICENSE', 'NOTICE', 'README.md', 'THIRD_PARTY_NOTICES.md', 'TRADEMARKS.md') + @($resourceFiles) + $runtimeFiles
foreach ($file in $installFiles) {
    $target = Join-Path $payload $file
    New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $target
}
$installFiles += 'DiyarDesk-source.zip'
$utf8 = New-Object Text.UTF8Encoding($true)
$fileLines = @()
$deleteLines = @()
$directories = @{}
foreach ($file in $installFiles) {
    if ($file -match '["$\r\n]') { throw 'Unsafe package path' }
    $dir = Split-Path $file
    $fileLines += 'SetOutPath "$INSTDIR' + $(if ($dir) { '\' + $dir } else { '' }) + '"'
    $fileLines += 'File "' + (Join-Path $payload $file) + '"'
    $deleteLines += 'Delete "$INSTDIR\' + $file + '"'
    while ($dir) { $directories[$dir] = $true; $dir = Split-Path $dir }
}
$deleteLines += $directories.Keys | Sort-Object Length -Descending | ForEach-Object { 'RMDir "$INSTDIR\' + $_ + '"' }
$fileList = Join-Path $payload 'files.nsh'
$deleteList = Join-Path $payload 'delete.nsh'
[IO.File]::WriteAllLines($fileList, [string[]]$fileLines, $utf8)
[IO.File]::WriteAllLines($deleteList, [string[]]$deleteLines, $utf8)
$output = Join-Path $dist "DiyarDesk-$version-win-x64-Setup.exe"
& $NsisCompiler /V2 "/DVERSION=$version" "/DPAYLOAD=$payload" "/DOUTPUT=$output" "/DFILE_LIST=$fileList" "/DDELETE_LIST=$deleteList" (Join-Path $PSScriptRoot 'installer.nsi')
if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed' }
$hash = (Get-FileHash -LiteralPath $output -Algorithm SHA256).Hash
[IO.File]::WriteAllText(($output + '.sha256'), "$hash  $([IO.Path]::GetFileName($output))`r`n", (New-Object Text.UTF8Encoding($false)))
$manifest = @($installFiles | ForEach-Object { @{ path = $_.Replace('\', '/'); sha256 = (Get-FileHash -LiteralPath (Join-Path $payload $_) -Algorithm SHA256).Hash } })
[IO.File]::WriteAllText(($output + '.manifest.json'), ($manifest | ConvertTo-Json -Depth 4), $utf8)
Copy-Item -LiteralPath (Join-Path $payload 'DiyarDesk-source.zip') -Destination (Join-Path $dist "DiyarDesk-$version-source.zip") -Force
Remove-Item -LiteralPath $payload -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "Installer: $output"
Write-Host "SHA256: $hash"
