# Checks, tests and builds the Blood version into `out`, with the time each step took.
New-Item -ItemType Directory -Force out | Out-Null
$failed = 0
function Step($name, [scriptblock]$what) {
  $t = [Diagnostics.Stopwatch]::StartNew()
  & $what 2>&1 | Out-String | Write-Host
  Write-Host "== $name exit $LASTEXITCODE after $([math]::Round($t.Elapsed.TotalSeconds, 1)) s"
  if ($LASTEXITCODE) { $script:failed++ }
}
Step fetch { blood pkg fetch }
Step check { blood check }
Step test { blood test core }
Step app { blood build token_usage.app.main -o out/token-usage.exe }
Step cli { blood build usage.cli.main -o out/usage.exe }
Step data { blood build token_usage.bench.data.main -o out/data.exe }
Step probe { blood build token_usage.bench.probe.main -o out/probe.exe }
Step measure { clang -O2 bench/windows/measure.c -o out/measure.exe -luser32 -lgdi32 -lwinmm -lpsapi }
exit $failed
