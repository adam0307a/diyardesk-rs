# Smoke-tests the NSIS installer end to end: silent install into a throwaway folder, checks the
# installed files and HKCU registration, then silent uninstall and checks the cleanup.
#
# It writes the same HKCU keys a real install does (Software\DesklandPreview\Installer, the
# "DesklandPreview" uninstall entry, the .deskland-preset association) and removes them again,
# so run it only on a disposable machine (CI runner, VM, Windows Sandbox), never on a PC that
# has DiyarDesk installed.
param(
    [string]$Installer,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$version = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'version.json') -Raw | ConvertFrom-Json).version
if (-not $Installer) { $Installer = Join-Path $root "dist\DiyarDesk-$version-win-x64-Setup.exe" }
if (-not (Test-Path -LiteralPath $Installer)) { throw "Installer not found: $Installer" }

$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DesklandPreview'
if ((Test-Path $uninstKey) -and -not $Force -and -not $env:CI) {
    throw 'DiyarDesk is installed on this machine; refusing to overwrite its registration (use a VM/CI or -Force).'
}

$dir = Join-Path ([IO.Path]::GetTempPath()) ('DiyarDeskInstallTest-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
$failures = New-Object System.Collections.Generic.List[string]
function Check([bool]$ok, [string]$what) {
    if ($ok) { Write-Host "  OK   $what" } else { Write-Host "  FAIL $what"; $failures.Add($what) }
}

Write-Host "Installing $([IO.Path]::GetFileName($Installer)) -> $dir"
# /D must be the last argument and unquoted (NSIS rule).
$p = Start-Process -FilePath $Installer -ArgumentList '/S', "/D=$dir" -Wait -PassThru
Check ($p.ExitCode -eq 0) "installer exit code 0 (got $($p.ExitCode))"

$exe = Join-Path $dir 'host\bin\DiyarDesk.exe'
Check (Test-Path -LiteralPath $exe) 'host\bin\DiyarDesk.exe installed'
Check (Test-Path -LiteralPath (Join-Path $dir 'Uninstall.exe')) 'Uninstall.exe written'
Check (Test-Path -LiteralPath (Join-Path $dir 'DiyarDesk-source.zip')) 'corresponding source archive installed'
foreach ($f in 'LICENSE', 'NOTICE', 'THIRD_PARTY_NOTICES.md', 'TRADEMARKS.md', 'resources\themes.json', 'resources\i18n\tr.json') {
    Check (Test-Path -LiteralPath (Join-Path $dir $f)) "$f installed"
}
$manifestPath = $Installer + '.manifest.json'
if (Test-Path -LiteralPath $manifestPath) {
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    $bad = @($manifest | Where-Object {
            $t = Join-Path $dir ($_.path -replace '/', '\')
            -not (Test-Path -LiteralPath $t) -or (Get-FileHash -LiteralPath $t -Algorithm SHA256).Hash -ne $_.sha256
        })
    Check ($bad.Count -eq 0) "all $($manifest.Count) manifest files present with matching SHA256 ($($bad.Count) mismatched)"
}
if (Test-Path -LiteralPath $exe) {
    $ver = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    Check ($ver -like "$version*") "DiyarDesk.exe product version $ver matches $version"
}
$reg = Get-ItemProperty $uninstKey -ErrorAction SilentlyContinue
Check ($null -ne $reg -and $reg.DisplayName -eq 'DiyarDesk') 'uninstall entry registered'
Check ($null -ne $reg -and $reg.DisplayVersion -eq $version) 'uninstall entry version'
Check ($null -ne $reg -and $reg.InstallLocation -eq $dir) 'uninstall entry install location'
Check (Test-Path 'HKCU:\Software\Classes\DiyarDesk.Preset\shell\open\command') '.deskland-preset association'
Check (Test-Path (Join-Path ([Environment]::GetFolderPath('Programs')) 'DiyarDesk\DiyarDesk.lnk')) 'Start menu shortcut'

Write-Host 'Uninstalling'
# _?= runs the uninstaller in place so we can wait for it (it then leaves only itself behind).
$u = Start-Process -FilePath (Join-Path $dir 'Uninstall.exe') -ArgumentList '/S', "_?=$dir" -Wait -PassThru
Check ($u.ExitCode -eq 0) "uninstaller exit code 0 (got $($u.ExitCode))"
Check (-not (Test-Path -LiteralPath $exe)) 'DiyarDesk.exe removed'
Check (-not (Test-Path -LiteralPath (Join-Path $dir 'resources'))) 'resources removed'
Check (-not (Test-Path $uninstKey)) 'uninstall entry removed'
Check (-not (Test-Path 'HKCU:\Software\Classes\DiyarDesk.Preset')) '.deskland-preset association removed'
Check (-not (Test-Path (Join-Path ([Environment]::GetFolderPath('Programs')) 'DiyarDesk'))) 'Start menu folder removed'
$left = @(Get-ChildItem -LiteralPath $dir -Recurse -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne 'Uninstall.exe' })
Check ($left.Count -eq 0) "no leftover files ($($left.Count): $(($left | Select-Object -First 5 | ForEach-Object Name) -join ', '))"
Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue

if ($failures.Count -gt 0) { throw "Installer smoke test failed: $($failures.Count) check(s)" }
Write-Host 'Installer smoke test passed.'
