# Records Claude Code stream-json sessions as replay fixtures for crates/lilith-cc (plan Phase 0).
# Runs real `claude -p` sessions: this uses your Claude account and can cost a few cents per scenario.
# Output: crates/lilith-cc/tests/fixtures/<scenario>.jsonl (stdout lines verbatim) + <scenario>.stdin.jsonl.
# Review the files before committing: they contain the prompts, paths and tool output of the scratch project.
#   powershell -ExecutionPolicy Bypass -File scripts\record-cc-fixtures.ps1
param([string]$Claude = 'claude')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'crates\lilith-cc\tests\fixtures'
$work = Join-Path $env:TEMP "lilith-cc-fixture-$(Get-Random)"
New-Item -ItemType Directory -Force $out, $work | Out-Null
Set-Content (Join-Path $work 'hello.txt') 'hello'
& $Claude --version | Write-Host

# Each scenario: one user turn. 'permission' needs an answer: the host denies it, so the deny path is recorded too.
$scenarios = [ordered]@{
  'text-only'  = 'Reply with exactly: ok'
  'read-file'  = 'Read hello.txt and tell me its contents in one word.'
  'edit-file'  = 'Append the line "world" to hello.txt.'
  'permission' = 'Run the shell command: echo lilith'
}
$cliArgs = @('-p', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose', '--include-partial-messages',
  '--permission-mode', 'default', '--permission-prompts', 'host', '--max-turns', '4')

foreach ($name in $scenarios.Keys) {
  $turn = @{ type = 'user'; message = @{ role = 'user'; content = @(@{ type = 'text'; text = $scenarios[$name] }) } } | ConvertTo-Json -Compress -Depth 6
  Set-Content -Encoding utf8 (Join-Path $out "$name.stdin.jsonl") $turn
  $psi = New-Object System.Diagnostics.ProcessStartInfo $Claude, ($cliArgs -join ' ')
  $psi.WorkingDirectory = $work; $psi.UseShellExecute = $false
  $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
  $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
  $p = [Diagnostics.Process]::Start($psi)
  $p.StandardInput.WriteLine($turn); $p.StandardInput.Flush()
  $lines = New-Object System.Collections.Generic.List[string]
  $deadline = (Get-Date).AddMinutes(3)
  while (-not $p.HasExited -and (Get-Date) -lt $deadline) {
    $line = $p.StandardOutput.ReadLine()
    if ($null -eq $line) { break }
    $lines.Add($line)
    $msg = $line | ConvertFrom-Json
    if ($msg.type -eq 'control_request') {   # deny every permission prompt; the reply shape is what lilith-cc sends
      $reply = @{ type = 'control_response'; response = @{ subtype = 'success'; request_id = $msg.request_id; response = @{ behavior = 'deny'; message = 'Denied in fixture recording.' } } } | ConvertTo-Json -Compress -Depth 6
      $p.StandardInput.WriteLine($reply); $p.StandardInput.Flush()
    }
    if ($msg.type -eq 'result') { $p.StandardInput.Close() }
  }
  if (-not $p.HasExited) { $p.Kill() }
  [IO.File]::WriteAllLines((Join-Path $out "$name.jsonl"), $lines)
  Write-Host "$name : $($lines.Count) lines"
}
Remove-Item -Recurse -Force $work
Write-Host "Now run: cargo test -p lilith-cc --test replay"
