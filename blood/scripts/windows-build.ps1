New-Item -ItemType Directory -Force out | Out-Null
$failed = 0
function Step($name, [scriptblock]$what) {
  $t = [Diagnostics.Stopwatch]::StartNew()
  & $what 2>&1 | Out-String | Write-Host
  Write-Host "== $name exit $LASTEXITCODE after $([int]$t.Elapsed.TotalSeconds) s"
  if ($LASTEXITCODE) { $script:failed++ }
}
Step fetch { blood pkg fetch }
Step check { blood check }
Step probe { blood build token_usage.bench.probe.main -o out/probe.exe }
Step cli { blood build token_usage.cli.main -o out/usage.exe }
Step app { blood build token_usage.app.main -o out/token-usage.exe }
Get-ChildItem out | Format-Table Name, Length | Out-String | Write-Host
exit $failed
