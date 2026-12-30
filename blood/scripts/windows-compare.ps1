<#
Compares the Rust version with the Blood version on this computer, with a made-up history.
Needs both builds: `cargo build --release` in the repository, then scripts\windows-build.ps1 here.

  scripts\windows-compare.ps1            reads small and large histories with both `usage` programs
  scripts\windows-compare.ps1 -Window    also opens both windows and uses them. Leave the mouse and
                                         the keyboard alone until it is done, about ten minutes.

Your own settings and history are not touched: both versions get folders of their own under `out`.
With -Window a copy that is installed is moved aside and put back at the end, because a start from
any other folder would install that build. Quit Token Usage in the tray first.
#>
param([switch]$Window, [string]$Rust = "..\target\release", [int]$Small = 5, [int]$Large = 400, [int]$Rounds = 3)
$ErrorActionPreference = "Stop"
$out = (Resolve-Path out).Path
$measure = "$out\measure.exe"
$folder = @{ Rust = (Resolve-Path $Rust).Path; Blood = $out }
$apps = "Rust", "Blood"
function Middle($v) { $s = @($v | Sort-Object); $s[[math]::Floor($s.Count / 2)] }
function Row($name, $values) {
  $cells = foreach ($a in $apps) { $v = @($values[$a]); if ($v.Count -gt 1) { "{0,10:N2} ({1:N2} to {2:N2})" -f (Middle $v), ($v | Measure-Object -Minimum).Minimum, ($v | Measure-Object -Maximum).Maximum } else { "{0,10}" -f $v[0] } }
  Write-Host ("{0,-34} {1,-34} {2}" -f $name, $cells[0], $cells[1])
}
function Values($lines) { $h = @{}; foreach ($l in $lines) { $n, $x = $l -split " ", 2; if ($x -as [double]) { $h[$n] = [double]$x } elseif ($x -eq "0" -or $x -match "^0\.0*$") { $h[$n] = 0.0 } else { $h[$n] = $x } }; $h }
function Use-History($size) {
  $h = "$out\history\$size"
  $env:TOKEN_USAGE_CLAUDE_HOME = "$h\claude"; $env:TOKEN_USAGE_CODEX_HOME = "$h\codex"; $env:TOKEN_USAGE_OPENCODE_HOME = "$h\opencode"
  $env:TOKEN_USAGE_CURSOR_HOME = $env:TOKEN_USAGE_KIRO_HOME = $env:TOKEN_USAGE_ANTIGRAVITY_HOME = "$h\none"
}
function New-Data($app, $size) {
  $d = "$out\settings\$app-$size"
  if (Test-Path $d) { Remove-Item -Recurse -Force $d }
  New-Item -ItemType Directory -Force $d | Out-Null
  Set-Content "$d\settings.json" '{"online":false}'
  Set-Content "$d\window.json" '{"x":20,"y":40,"width":980,"height":640}'
  $env:TOKEN_USAGE_DATA_DIR = $d
}
foreach ($size in "small", "large") {
  if (!(Test-Path "$out\history\$size")) { & "$out\data.exe" "$out\history\$size" $(if ($size -eq "small") { $Small } else { $Large }) }
}
Write-Host ("{0,-34} {1,-34} {2}" -f "middle (best to worst)", "Rust", "Blood")
Row "token-usage.exe, MB" @{ Rust = [math]::Round((Get-Item "$($folder.Rust)\token-usage.exe").Length / 1MB, 1); Blood = [math]::Round((Get-Item "$out\token-usage.exe").Length / 1MB, 1) }
Row "usage.exe, MB" @{ Rust = [math]::Round((Get-Item "$($folder.Rust)\usage.exe").Length / 1MB, 1); Blood = [math]::Round((Get-Item "$out\usage.exe").Length / 1MB, 1) }
foreach ($size in "small", "large") {
  Use-History $size
  $figures = @{}
  foreach ($state in "first read", "later read") {
    $wall = @{ Rust = @(); Blood = @() }; $cpu = @{ Rust = @(); Blood = @() }; $peak = @{ Rust = @(); Blood = @() }
    # One after the other, so that a slow moment of the computer falls on both.
    foreach ($i in 1..7) {
      foreach ($a in $apps) {
        if ($state -eq "first read") { New-Data $a $size } else { $env:TOKEN_USAGE_DATA_DIR = "$out\settings\$a-$size" }
        $r = Values (& $measure run 1 "$($folder[$a])\usage.exe" --offline --refresh --json --period 90d)
        $wall[$a] += $r.wall_ms_best; $cpu[$a] += $r.cpu_ms_best; $peak[$a] += $r.peak_mb_best
      }
    }
    Row "$size history, $state, ms" $wall
    Row "  processor time, ms" $cpu
    Row "  most memory, MB" $peak
  }
  foreach ($a in $apps) {
    $env:TOKEN_USAGE_DATA_DIR = "$out\settings\$a-$size"
    $j = & "$($folder[$a])\usage.exe" --offline --json --period 90d | Out-String | ConvertFrom-Json
    # Both say when they were asked, which is never the same moment. Rust writes folders with \\?\ in front.
    $figures[$a] = @(($j | ConvertTo-Json -Depth 20).Replace('"\\\\?\\', '"') -split "`r?`n" | Where-Object { $_ -notmatch '"(ends_at|refreshed_at)"' })
  }
  $different = @(Compare-Object $figures.Rust $figures.Blood)
  Write-Host "$size history: $(if ($different.Count) { "$($different.Count) lines differ" } else { "all $($figures.Rust.Count) lines of figures are the same" })"
  $different | Select-Object -First 12 | Out-String | Write-Host
}
if (!$Window) { exit 0 }

$installed = Join-Path ([Environment]::GetFolderPath("LocalApplicationData")) "Token Usage\token-usage.exe"
if (Get-Process token-usage -ErrorAction SilentlyContinue) { throw "Quit Token Usage in the tray first" }
$aside = "$installed.aside"
if (Test-Path $aside) { throw "$aside is left from an earlier try. Put it back first." }
if (Test-Path $installed) { Move-Item $installed $aside }
New-Item -ItemType Directory -Force (Split-Path $installed) | Out-Null
try {
  foreach ($size in "small", "large") {
    Use-History $size
    $all = @{ Rust = @{}; Blood = @{} }; $order = @()
    foreach ($a in $apps) { New-Data $a $size }
    foreach ($i in 0..$Rounds) {
      foreach ($a in $apps) {
        Copy-Item "$($folder[$a])\token-usage.exe" $installed -Force
        $env:TOKEN_USAGE_DATA_DIR = "$out\settings\$a-$size"
        $lines = @(& $measure window "Token Usage" 8 $installed)
        Start-Sleep 1
        if ($i -eq 0) { continue } # the first start reads the history and fills the system's caches
        $order = $lines | ForEach-Object { ($_ -split " ")[0] }
        $r = Values $lines
        foreach ($n in $r.Keys) { $all[$a][$n] = @($all[$a][$n] | Where-Object { $_ -ne $null }) + $r[$n] }
      }
    }
    Write-Host "`nwindow, $size history"
    foreach ($n in $order) { if ($n -ne "size") { Row "  $n" @{ Rust = $all.Rust[$n]; Blood = $all.Blood[$n] } } }
  }
} finally {
  Start-Sleep 1
  Remove-Item $installed -Force -ErrorAction SilentlyContinue
  if (Test-Path $aside) { Move-Item $aside $installed }
}
