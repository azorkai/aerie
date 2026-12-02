<#
.SYNOPSIS
  Measure memory (and CPU) of a running program: aerie, or a browser showing the same feed.

.EXAMPLE
  # Start aerie yourself, sign in or browse as a guest, scroll the feed once, then:
  ./scripts/measure.ps1 -Process aerie

.EXAMPLE
  # Browser: open https://bsky.app in a fresh window with no other tabs, scroll the same feed, then
  # sum every process of that browser.
  ./scripts/measure.ps1 -Process chrome

.NOTES
  Memory is the working set (what Task Manager shows) and private bytes, summed over all
  processes with that name. CPU is "% of one core" over the window.
#>
param(
    [Parameter(Mandatory = $true)][string]$Process,
    [int]$Warmup = 20,
    [int]$Window = 60
)

$ErrorActionPreference = "Stop"
$cores = [Environment]::ProcessorCount
function Get-Procs { Get-Process -Name $Process -ErrorAction SilentlyContinue }

Write-Host "measuring '$Process', warming up $Warmup s..."
Start-Sleep -Seconds $Warmup
$p0 = Get-Procs
if (-not $p0) { throw "no matching process" }
$cpu0 = ($p0 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$t0 = Get-Date
$peak = 0
$samples = @()
while (((Get-Date) - $t0).TotalSeconds -lt $Window) {
    Start-Sleep -Seconds 2
    $ws = (Get-Procs | Measure-Object -Property WorkingSet64 -Sum).Sum
    $samples += $ws
    if ($ws -gt $peak) { $peak = $ws }
}
$p1 = Get-Procs
$cpu1 = ($p1 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$priv = ($p1 | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$elapsed = ((Get-Date) - $t0).TotalSeconds
$avg = ($samples | Measure-Object -Average).Average
$cpu = ($cpu1 - $cpu0) / $elapsed * 100

"{0} processes" -f @($p1).Count
"working set: avg {0:N0} MB, peak {1:N0} MB" -f ($avg / 1MB), ($peak / 1MB)
"private bytes: {0:N0} MB" -f ($priv / 1MB)
"CPU: {0:N1}% of one core ({1:N2}% of the machine)" -f $cpu, ($cpu / $cores)
