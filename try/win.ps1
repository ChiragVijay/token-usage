param([string]$Old,[string]$New,[string]$Mode)
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class U {
 public delegate bool F(IntPtr h,IntPtr p); [StructLayout(LayoutKind.Sequential)] public struct R{public int l,t,r,b;}
 [DllImport("user32")] static extern bool EnumWindows(F f,IntPtr p);
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h,StringBuilder s,int n);
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h,StringBuilder s,int n);
 [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr h,out int p);
 [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h); [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32")] public static extern bool PostMessageW(IntPtr h,int m,IntPtr w,IntPtr l);
 public static IntPtr Main,Tray;
 public static string List(int pid){var o=new List<string>();Main=Tray=IntPtr.Zero;EnumWindows((h,x)=>{int p;GetWindowThreadProcessId(h,out p);if(p!=pid)return true;var c=new StringBuilder(99);var t=new StringBuilder(99);GetClassNameW(h,c,99);GetWindowTextW(h,t,99);
  if(c.ToString()=="tray_icon_app")Tray=h; if(c.ToString()=="Zed::Window"){R r;GetWindowRect(h,out r);if(t.Length>0)Main=h;o.Add("'"+t+"' visible="+IsWindowVisible(h)+" at "+r.l+","+r.t+" "+(r.r-r.l)+"x"+(r.b-r.t));}return true;},IntPtr.Zero);return String.Join(" | ",o);}
}
"@
$inst="$env:LOCALAPPDATA\Token Usage\token-usage.exe"
$env:TOKEN_USAGE_DATA_DIR="$env:RUNNER_TEMP\data"; New-Item -ItemType Directory -Force $env:TOKEN_USAGE_DATA_DIR | Out-Null; Set-Content "$env:TOKEN_USAGE_DATA_DIR\settings.json" '{"online":false}'
function Procs { Get-Process token-usage -EA SilentlyContinue | % { "   pid $($_.Id) $($_.Path): $([U]::List($_.Id))" } }
function See($w){ Write-Host "[$Mode] $w"; Procs | Write-Host }
function Hash { (Get-FileHash $inst).Hash.Substring(0,12) }
Start-Process $Old; Start-Sleep 12; See "installed app started"; $h=Hash; Write-Host "   installed: $h"
if($Mode -eq "dev"){ $j=Start-Process cargo -ArgumentList "run","--locked" -PassThru -WindowStyle Hidden } 
if($Mode -eq "release"){ Copy-Item $New "$env:RUNNER_TEMP\copy.exe"; $env:CARGO_MANIFEST_DIR="x"; Start-Process $New; $env:CARGO_MANIFEST_DIR=$null }
Start-Sleep 12; See "after cargo run"; Write-Host "   installed unchanged: $((Hash) -eq $h)"
$dev=Get-Process token-usage | ? { $_.Path -ne $inst } | Select -First 1
[void][U]::List($dev.Id); $m=[U]::Main; $t=[U]::Tray
function Tray($l){ [void][U]::PostMessageW($t,6002,[IntPtr]::Zero,[IntPtr]$l) }
[void][U]::PostMessageW($m,0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 1; See "test build closed to the tray"
Tray 0x201; Tray 0x202; Start-Sleep 2; See "left click on its tray icon"
Tray 0x201; Tray 0x202; Start-Sleep 2; See "second left click"
if($Mode -eq "release"){ $dev | Stop-Process -Force; Start-Process "$env:RUNNER_TEMP\copy.exe"; Start-Sleep 15; See "release file opened normally"; Write-Host "   installed replaced: $((Hash) -ne $h)" }
Get-Process token-usage -EA SilentlyContinue | Stop-Process -Force; exit 0
