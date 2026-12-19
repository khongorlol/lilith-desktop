# Lilith memory check (plan section 0): private bytes of the whole Lilith process tree, after she has idled.
# Works for 1.0.x (Electron + PowerShell watchers) and 2.x (one native process). Ollama and the `claude` CLI child
# are reported separately and are not counted against the cap.
#   powershell -ExecutionPolicy Bypass -File scripts\measure.ps1 [-WaitMinutes 5] [-CapMB 300] [-Name lilith-rs.exe]
param([double]$WaitMinutes = 5, [int]$CapMB = 300, [string]$Name = 'Lilith.exe')
$ErrorActionPreference = 'Stop'

if ($WaitMinutes -gt 0) { Write-Host "Waiting $WaitMinutes min with Lilith idle..."; Start-Sleep -Seconds ([int]($WaitMinutes * 60)) }

$all = Get-CimInstance Win32_Process
$roots = $all | Where-Object { $_.Name -ieq $Name -and -not ($all | Where-Object ProcessId -eq $_.ParentProcessId | Where-Object Name -ieq $Name) }
if (-not $roots) { Write-Error 'Lilith is not running.'; exit 2 }

$tree = New-Object System.Collections.Generic.List[object]
$queue = New-Object System.Collections.Generic.Queue[object]
$roots | ForEach-Object { $queue.Enqueue($_) }
while ($queue.Count) {
  $p = $queue.Dequeue(); $tree.Add($p)
  $all | Where-Object ParentProcessId -eq $p.ProcessId | ForEach-Object { $queue.Enqueue($_) }
}

# Not ours to count (plan section 0): the claude CLI and its node, Ollama.
$excluded = { param($p) $p.Name -match '^(ollama.*|llama-server|claude)\.exe$' -or ($p.Name -ieq 'node.exe' -and $p.CommandLine -match 'claude-code') }
$rows = foreach ($p in $tree) {
  [pscustomobject]@{ Name = $p.Name; Pid = $p.ProcessId; PrivateMB = [math]::Round($p.PrivatePageCount / 1MB, 1); Counted = -not (& $excluded $p) }
}
$rows | Sort-Object PrivateMB -Descending | Format-Table -AutoSize | Out-String | Write-Host
$total = [math]::Round(($rows | Where-Object Counted | Measure-Object PrivateMB -Sum).Sum, 1)
$version = (Get-Item ($roots | Select-Object -First 1).ExecutablePath).VersionInfo.ProductVersion
$verdict = if ($total -le $CapMB) { 'within cap' } else { 'OVER CAP: do not publish' }
# One line for docs/RELEASE.md
"| $(Get-Date -Format 'yyyy-MM-dd HH:mm') | $version | $total MB private | cap $CapMB MB | $verdict |"
if ($total -gt $CapMB) { exit 1 }
