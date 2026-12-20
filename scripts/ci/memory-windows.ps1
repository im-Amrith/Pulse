# Starts Pulse in smoke-test mode, measures it after 8 seconds, then waits for it to exit.
# Memory is Pulse.exe plus every process it started (the WebView2 browser, renderer and GPU processes),
# as "private working set": the number Task Manager shows in its Memory column.
param([Parameter(Mandatory)] [string] $Exe)
$env:PULSE_SMOKE_TEST = '1'
$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput smoke.log -RedirectStandardError smoke-err.log
Start-Sleep -Seconds 8
$all = Get-CimInstance Win32_Process
$tree = @($p.Id); $grew = $true
while ($grew) { $grew = $false; foreach ($x in $all) { if ($tree -contains $x.ParentProcessId -and -not ($tree -contains $x.ProcessId)) { $tree += $x.ProcessId; $grew = $true } } }
$rows = foreach ($id in $tree) {
  $proc = Get-Process -Id $id -ErrorAction SilentlyContinue
  $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$id" -ErrorAction SilentlyContinue
  if ($proc) { [pscustomobject]@{ Name = $proc.ProcessName; PrivateWS_MB = [math]::Round(($perf.WorkingSetPrivate | Select-Object -First 1) / 1MB, 1); WS_MB = [math]::Round($proc.WorkingSet64 / 1MB, 1) } }
}
$rows | Format-Table -AutoSize | Out-String | Write-Host
$priv = ($rows | Measure-Object PrivateWS_MB -Sum).Sum
$ws = ($rows | Measure-Object WS_MB -Sum).Sum
Write-Host "PULSE_MEMORY total private working set: $([math]::Round($priv)) MB (working set incl. shared: $([math]::Round($ws)) MB) across $($rows.Count) processes"
if (-not $p.WaitForExit(60000)) { $p.Kill(); throw 'Pulse did not exit within 60 s' }
Get-Content smoke.log -ErrorAction SilentlyContinue | Select-Object -Last 20
if ($p.ExitCode -ne 0) { Get-Content smoke-err.log -ErrorAction SilentlyContinue | Select-Object -Last 20; throw "Smoke test failed (exit code $($p.ExitCode))" }
