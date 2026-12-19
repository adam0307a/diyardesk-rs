param(
    [int]$DurationSeconds = 15,
    [int]$IntervalMs = 1000,
    [string]$Theme = "",
    [string]$JsonOut = ""
)

$ErrorActionPreference = 'Stop'

if ($DurationSeconds -lt 3) { $DurationSeconds = 3 }
if ($IntervalMs -lt 250) { $IntervalMs = 250 }

$root = Split-Path -Parent $PSScriptRoot
$exeCandidates = @(
    (Join-Path $root 'host\bin\DiyarDesk.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\DiyarDesk\DiyarDesk.exe'),
    (Join-Path ${env:ProgramFiles} 'DiyarDesk\DiyarDesk.exe')
)
$ctlExe = $null
foreach ($cand in $exeCandidates) {
    if ($cand -and (Test-Path -LiteralPath $cand)) {
        $ctlExe = $cand
        break
    }
}

$hosts = @(Get-Process -Name 'DiyarDesk' -ErrorAction SilentlyContinue)
if ($hosts.Count -eq 0) {
    Write-Error "DiyarDesk.exe is not currently running. Launch DiyarDesk first and re-run this script."
    exit 1
}

if ($Theme -ne "" -and $ctlExe) {
    Write-Host "Switching theme via IPC (--ctl setwp $Theme)..."
    & $ctlExe --ctl setwp $Theme | Out-Null
    Start-Sleep -Seconds 2
}

$osInfo = Get-CimInstance Win32_OperatingSystem
$cpuInfo = @(Get-CimInstance Win32_Processor)
$gpuInfos = @(Get-CimInstance Win32_VideoController)

$logicalCores = 0
$cpuNames = New-Object System.Collections.Generic.List[string]
foreach ($c in $cpuInfo) {
    $logicalCores += [int]$c.NumberOfLogicalProcessors
    if ($c.Name) { $cpuNames.Add($c.Name.Trim()) }
}
if ($logicalCores -le 0) { $logicalCores = [Environment]::ProcessorCount }

$gpuSummaries = New-Object System.Collections.Generic.List[string]
foreach ($g in $gpuInfos) {
    $vramMb = 0
    if ($g.AdapterRAM) { $vramMb = [Math]::Round(([double]$g.AdapterRAM) / 1MB, 0) }
    $gpuSummaries.Add(("{0} (driver {1}, AdapterRAM {2} MB)" -f $g.Name, $g.DriverVersion, $vramMb))
}

Add-Type -AssemblyName System.Windows.Forms
$screens = [System.Windows.Forms.Screen]::AllScreens
$screenList = New-Object System.Collections.Generic.List[string]
foreach ($s in $screens) {
    $tag = if ($s.Primary) { 'primary' } else { 'secondary' }
    $screenList.Add(("{0}x{1} ({2})" -f $s.Bounds.Width, $s.Bounds.Height, $tag))
}

function Get-DiyarDeskTreeSnapshot([int[]]$hostPids) {
    $hostWs = 0.0
    $hostPriv = 0.0
    $hostCpuSec = 0.0
    $hostCount = 0

    foreach ($hp in $hostPids) {
        $proc = Get-Process -Id $hp -ErrorAction SilentlyContinue
        if ($proc) {
            $hostCount++
            $hostWs += $proc.WorkingSet64 / 1MB
            $hostPriv += $proc.PrivateMemorySize64 / 1MB
            try { $hostCpuSec += $proc.TotalProcessorTime.TotalSeconds } catch {}
        }
    }

    return @{
        HostCount = $hostCount
        HostWsMb = $hostWs
        HostPrivMb = $hostPriv
        TotalWsMb = $hostWs
        TotalPrivMb = $hostPriv
        TotalCpuSec = $hostCpuSec
    }
}

$sampleCount = [Math]::Max(2, [int][Math]::Ceiling(($DurationSeconds * 1000.0) / $IntervalMs))
$samples = New-Object System.Collections.Generic.List[hashtable]

Write-Host ("Sampling DiyarDesk for {0}s ({1} samples @ {2} ms)..." -f $DurationSeconds, $sampleCount, $IntervalMs)
$sw = [System.Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $sampleCount; $i++) {
    $curHosts = @(Get-Process -Name 'DiyarDesk' -ErrorAction SilentlyContinue)
    if ($curHosts.Count -eq 0) {
        Write-Warning "DiyarDesk process exited during sampling."
        break
    }
    $hostPids = @($curHosts | ForEach-Object { $_.Id })
    $snap = Get-DiyarDeskTreeSnapshot $hostPids
    $snap['ElapsedSec'] = $sw.Elapsed.TotalSeconds
    $samples.Add($snap)
    if ($i + 1 -lt $sampleCount) {
        Start-Sleep -Milliseconds $IntervalMs
    }
}
$sw.Stop()

if ($samples.Count -eq 0) {
    Write-Error "No samples collected."
    exit 1
}

$avgHostWs = ($samples | ForEach-Object { $_['HostWsMb'] } | Measure-Object -Average).Average
$avgTotalWs = ($samples | ForEach-Object { $_['TotalWsMb'] } | Measure-Object -Average).Average
$peakTotalWs = ($samples | ForEach-Object { $_['TotalWsMb'] } | Measure-Object -Maximum).Maximum
$avgTotalPriv = ($samples | ForEach-Object { $_['TotalPrivMb'] } | Measure-Object -Average).Average

$cpuPct = 0.0
if ($samples.Count -ge 2) {
    $first = $samples[0]
    $last = $samples[$samples.Count - 1]
    $dt = $last['ElapsedSec'] - $first['ElapsedSec']
    $dCpu = $last['TotalCpuSec'] - $first['TotalCpuSec']
    if ($dt -gt 0.1 -and $dCpu -ge 0) {
        $cpuPct = ($dCpu / ($dt * $logicalCores)) * 100.0
    }
}

$modeLabel = 'Rust OpenGL 3.3'
$themeLabel = if ($Theme -ne "") { $Theme } else { '(active)' }

Write-Host ""
Write-Host "=== DiyarDesk Windows Benchmark Summary ==="
Write-Host ("OS:        {0} (Build {1})" -f $osInfo.Caption.Trim(), $osInfo.BuildNumber)
Write-Host ("CPU:       {0} ({1} logical cores)" -f ($cpuNames -join ', '), $logicalCores)
Write-Host ("GPU:       {0}" -f ($gpuSummaries -join ' | '))
Write-Host ("Displays:  {0}" -f ($screenList -join ', '))
Write-Host ("Mode:      {0} | Theme: {1}" -f $modeLabel, $themeLabel)
Write-Host ("Total RAM: {0:N1} MB avg WS (peak {1:N1} MB WS | {2:N1} MB avg private)" -f $avgTotalWs, $peakTotalWs, $avgTotalPriv)
Write-Host ("CPU Avg:   {0:N2}% (normalized across {1} logical cores)" -f $cpuPct, $logicalCores)
Write-Host ""
Write-Host "Markdown row:"
Write-Host ("| {0} | {1} | {2} | {3} | {4:N0} MB | {5:N2}% |" -f `
    ($gpuSummaries -join ' / '), ($screenList -join ' + '), $modeLabel, $themeLabel, $avgTotalWs, $cpuPct)

if ($JsonOut -ne "") {
    $report = [ordered]@{
        timestampUtc = (Get-Date).ToUniversalTime().ToString('o')
        os = ("{0} (Build {1})" -f $osInfo.Caption.Trim(), $osInfo.BuildNumber)
        cpu = ($cpuNames -join ', ')
        logicalCores = $logicalCores
        gpus = @($gpuSummaries)
        displays = @($screenList)
        mode = $modeLabel
        theme = $themeLabel
        durationSeconds = [Math]::Round($sw.Elapsed.TotalSeconds, 2)
        samples = $samples.Count
        hostAvgWsMb = [Math]::Round($avgHostWs, 2)
        totalAvgWsMb = [Math]::Round($avgTotalWs, 2)
        totalPeakWsMb = [Math]::Round($peakTotalWs, 2)
        totalAvgPrivateMb = [Math]::Round($avgTotalPriv, 2)
        cpuAvgPercent = [Math]::Round($cpuPct, 2)
    }
    $json = $report | ConvertTo-Json -Depth 4
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($JsonOut, $json, $utf8NoBom)
    Write-Host ("Saved JSON report to: {0}" -f $JsonOut)
}
