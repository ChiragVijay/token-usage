# Runs the probe, then the window, and keeps pictures of the screen.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Picture($name) {
  $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
  $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$PWD\out\$name.png"); $g.Dispose()
}
Push-Location out
& .\probe.exe 2>&1 | Out-String | Write-Host
Pop-Location
$env:PROBE_SECONDS = 1
$p = Start-Process out\token-usage.exe -PassThru -RedirectStandardError out\app.log -RedirectStandardOutput out\app.out
Start-Sleep 2.5; Picture main
Start-Sleep 3; Picture quick
Start-Sleep 3; Picture again
$p.Refresh(); if (!$p.HasExited) { Write-Host "memory $([int]($p.WorkingSet64/1MB)) MB, private $([int]($p.PrivateMemorySize64/1MB)) MB, processor $($p.TotalProcessorTime.TotalMilliseconds) ms" }
if (!$p.WaitForExit(8000)) { Write-Host "still running, stopped"; $p.Kill() }
Write-Host "exit $($p.ExitCode)"
Get-Content out\app.log | Write-Host
exit 0
