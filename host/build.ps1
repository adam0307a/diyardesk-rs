# Build DiyarDesk pure Rust Windows host (native/diyardesk-win + statically linked native/diyardesk-gl).
# Zero .NET Framework, zero C#, zero WebView2.
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$bin = Join-Path $root 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null

$cargoExe = $null
$cargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
if ($cargoCmd) {
    $cargoExe = $cargoCmd.Source
} else {
    $userCargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $userCargo) { $cargoExe = $userCargo }
}
if (-not $cargoExe) {
    throw 'Cargo (Rust toolchain) bulunamadı. https://rustup.rs üzerinden Rust kurun.'
}

$winCrateDir = Join-Path $root '..\native\diyardesk-win'
if (-not (Test-Path -LiteralPath (Join-Path $winCrateDir 'Cargo.toml'))) {
    throw "Saf Rust Windows host bulunamadı: $winCrateDir"
}

Write-Host "Derleniyor: native\diyardesk-win (cargo build --release)..."
Push-Location $winCrateDir
try {
    & $cargoExe build --release
    if ($LASTEXITCODE -ne 0) { throw 'Rust Windows host (diyardesk_win) derlenemedi' }
} finally {
    Pop-Location
}

$builtExe = Join-Path $winCrateDir 'target\release\DiyarDesk.exe'
if (-not (Test-Path -LiteralPath $builtExe)) {
    throw "Beklenen ikili dosya üretilemedi: $builtExe"
}

$destExe = Join-Path $bin 'DiyarDesk.exe'
if (Test-Path -LiteralPath $destExe) {
    $locked = $false
    try {
        $fs = [System.IO.File]::Open($destExe, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $fs.Close()
    } catch {
        $locked = $true
    }
    if ($locked) {
        Write-Warning "DiyarDesk.exe kullanımda. Önce çalışan DiyarDesk uygulamasını kapatın (--exit)."
    }
}

Copy-Item -LiteralPath $builtExe -Destination $destExe -Force
Copy-Item -LiteralPath (Join-Path $root 'DesklandPreview.ico') -Destination (Join-Path $bin 'DesklandPreview.ico') -Force

# Clean up legacy C# / split DLL artifacts if present.
Remove-Item -LiteralPath (Join-Path $bin 'Deskland.exe') -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath (Join-Path $bin 'Deskland-version.cs') -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath (Join-Path $bin 'DiyarDesk-version.cs') -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath (Join-Path $bin 'diyardesk_gl.dll') -Force -ErrorAction SilentlyContinue

Write-Host "Saf Rust derlemesi tamamlandı: $destExe"
