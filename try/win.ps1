param([string]$Old,[string]$New)
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class U {
 public delegate bool F(IntPtr h,IntPtr p); [StructLayout(LayoutKind.Sequential)] public struct R{public int l,t,r,b;}
 [DllImport("user32")] static extern bool EnumWindows(F f,IntPtr p);
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h,StringBuilder s,int n);
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h,StringBuilder s,int n);
 [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr h,out int p);
 [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h); [DllImport("user32")] static extern bool IsIconic(IntPtr h); [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32")] static extern IntPtr GetForegroundWindow(); [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32")] public static extern bool ShowWindowAsync(IntPtr h,int c);
 [DllImport("user32")] public static extern bool PostMessageW(IntPtr h,int m,IntPtr w,IntPtr l);
 [DllImport("user32")] static extern void keybd_event(byte k,byte s,int f,IntPtr e); public static void Key(byte k){keybd_event(k,0,0,IntPtr.Zero);keybd_event(k,0,2,IntPtr.Zero);}
 static string T(IntPtr h){var t=new StringBuilder(99);GetWindowTextW(h,t,99);return t.ToString();} static string C(IntPtr h){var t=new StringBuilder(99);GetClassNameW(h,t,99);return t.ToString();}
 [DllImport("user32")] static extern bool SetCursorPos(int x,int y); [DllImport("user32")] static extern void mouse_event(int f,int x,int y,int d,IntPtr e);
 public static void OpenButton(){R r;GetWindowRect(Quick,out r);SetCursorPos(r.r-68,r.b-36);System.Threading.Thread.Sleep(300);mouse_event(2,0,0,0,IntPtr.Zero);mouse_event(4,0,0,0,IntPtr.Zero);}
 public static IntPtr Main,Tray,Quick; public static bool MainShown,MainMin,Menu; public static int MainZ,QuickZ,OtherZ;
 public static string Look(int pid,string other){Main=Tray=Quick=IntPtr.Zero;MainShown=MainMin=Menu=false;MainZ=QuickZ=OtherZ=99;int z=0;EnumWindows((h,x)=>{int p;GetWindowThreadProcessId(h,out p);bool v=IsWindowVisible(h);if(v)z++;if(T(h).Contains(other)&&v&&OtherZ==99)OtherZ=z;if(p!=pid)return true;string c=C(h);
  if(c=="tray_icon_app")Tray=h; if(c=="#32768"&&v)Menu=true; if(c=="Zed::Window"){if(T(h).Length>0){Main=h;MainShown=v;MainMin=IsIconic(h);if(v)MainZ=z;}else if(v){Quick=h;QuickZ=z;}}return true;},IntPtr.Zero);
  R r=new R();if(Quick!=IntPtr.Zero)GetWindowRect(Quick,out r);
  return String.Format("full window: {0}; quick view: {1}; menu: {2}; in front: '{3}'",!MainShown?"hidden":MainMin?"minimized":"shown, z"+MainZ,Quick==IntPtr.Zero?"no":"yes z"+QuickZ+" at "+r.l+","+r.t+" "+(r.r-r.l)+"x"+(r.b-r.t),Menu,T(GetForegroundWindow()));}
}
"@
$inst="$env:LOCALAPPDATA\Token Usage\token-usage.exe"; $data="$env:LOCALAPPDATA\token-usage"; $devdata="$env:LOCALAPPDATA\token-usage-development"
$run="HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$script:bad=0
function Say($t){ Write-Host "RESULT $t" }
function Check($name,$ok){ if($ok){ Say "  ok    $name" } else { $script:bad++; Say "  WRONG $name" } }
function Hash($f){ if(Test-Path $f){ (Get-FileHash $f).Hash.Substring(0,12) } else { "none" } }
function Find($path){ Get-Process token-usage -EA SilentlyContinue | ? { $_.Path -eq $path } | Select -First 1 }
function Look($p){ $s=[U]::Look($p.Id,"Notepad"); Say "        $s" }
function Wait($path){ foreach($i in 1..40){ $p=Find $path; if($p){ [void][U]::Look($p.Id,"Notepad"); if([U]::Main -ne 0 -and [U]::Tray -ne 0){ Start-Sleep 2; return $p } }; Start-Sleep 1 }; $null }
function Tray($l){ [void][U]::PostMessageW([U]::Tray,6002,[IntPtr]::Zero,[IntPtr]$l) }
function Click { Tray 0x201; Tray 0x202; Start-Sleep 2 }
function Close($p){ [void][U]::Look($p.Id,"Notepad"); [void][U]::PostMessageW([U]::Main,0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 1 }
function Clicks($p,$who){
 Say "$who, tray clicks"
 Close $p; Look $p; Check "closed: full window hidden" (-not [U]::MainShown)
 Click; Look $p; Check "left click: quick view opens, full window stays hidden, no menu" ([U]::Quick -ne 0 -and -not [U]::MainShown -and -not [U]::Menu)
 Click; Look $p; Check "second click: quick view closes, full window stays hidden" ([U]::Quick -eq 0 -and -not [U]::MainShown)
 Tray 0x204; Tray 0x205; Start-Sleep 2; Look $p; Check "right click: menu, and no window" ([U]::Menu -and [U]::Quick -eq 0 -and -not [U]::MainShown); [U]::Key(0x1B); Start-Sleep 1; [U]::Key(0x1B); Start-Sleep 1
 [void][U]::PostMessageW([U]::Tray,0x111,[IntPtr]1002,[IntPtr]::Zero); Start-Sleep 2; Look $p; Check "menu, Quick view: only quick view" ([U]::Quick -ne 0 -and -not [U]::MainShown); Click
 [void][U]::PostMessageW([U]::Tray,0x111,[IntPtr]1001,[IntPtr]::Zero); Start-Sleep 2; Look $p; Check "menu, Open Token Usage: full window" ([U]::MainShown -and [U]::Quick -eq 0)
 [void][U]::ShowWindowAsync([U]::Main,6); Start-Sleep 1; Click; Look $p; Check "left click while minimized: stays minimized" ([U]::Quick -ne 0 -and [U]::MainMin); Click
 [void][U]::ShowWindowAsync([U]::Main,9); Start-Sleep 1; $n=(Get-Process notepad | ? { $_.MainWindowHandle -ne 0 } | Select -First 1).MainWindowHandle
 [void][U]::ShowWindowAsync($n,6); Start-Sleep 1; [void][U]::ShowWindowAsync($n,9); Start-Sleep 1; Look $p; $behind=[U]::OtherZ -lt [U]::MainZ; Say "        Notepad z$([U]::OtherZ)"
 Click; Look $p; Say "        Notepad z$([U]::OtherZ)"; Check "left click with the full window behind Notepad: it stays behind" ($behind -and [U]::Quick -ne 0 -and [U]::OtherZ -lt [U]::MainZ); Click
 Close $p; Click; [void][U]::Look($p.Id,"Notepad"); [U]::OpenButton(); Start-Sleep 2; Look $p; Check "Open window in quick view: full window, quick view gone" ([U]::MainShown -and [U]::Quick -eq 0)
 Close $p
}
Start-Process notepad; Start-Sleep 2
Say "no app installed yet"; $j=Start-Process cargo -ArgumentList "run","--locked" -PassThru -WindowStyle Hidden
$dbg=(Join-Path $PWD target\debug\token-usage.exe); $p=Wait $dbg
Check "cargo run opens the build" ($null -ne $p); Check "it installed nothing" (-not (Test-Path $inst)); $p | Stop-Process -Force; Start-Sleep 1
Start-Process $Old; $i=Wait $inst; Check "0.4.2 installed and running" ($null -ne $i); Close $i; Start-Sleep 1
Set-Content "$data\settings.json" '{"online":false,"dark":true}'; New-ItemProperty $run "Token Usage" -Value "`"$inst`" --tray" -Force | Out-Null
$h=Hash $inst; $s=Hash "$data\settings.json"; $r=(Get-ItemProperty $run)."Token Usage"
foreach($m in "debug","release"){
 Say "installed 0.4.2 closed to the tray, then cargo run $(if($m -eq 'release'){'--release'})"
 $a=@("run","--locked"); if($m -eq "release"){ $a+="--release" }; Start-Process cargo -ArgumentList $a -WindowStyle Hidden
 $path=(Join-Path $PWD "target\$m\token-usage.exe"); $p=Wait $path; Check "the build opens from target\$m" ($null -ne $p); Look $p; Check "its full window shows" ([U]::MainShown)
 Clicks $p "cargo run ($m)"
 Look $i; Check "installed app still runs, still hidden" ((Find $inst).Id -eq $i.Id -and -not [U]::MainShown)
 Check "installed program unchanged" ((Hash $inst) -eq $h); Check "installed settings unchanged" ((Hash "$data\settings.json") -eq $s); Check "startup entry unchanged" ((Get-ItemProperty $run)."Token Usage" -eq $r)
 Check "the build keeps its own data" (Test-Path "$devdata\usage.db")
 $p | Stop-Process -Force; Start-Sleep 1
}
Remove-ItemProperty $run "Token Usage"
Say "the new version opened like a download, over the running 0.4.2"
Copy-Item $New "$env:RUNNER_TEMP\token-usage-new.exe"; Start-Process "$env:RUNNER_TEMP\token-usage-new.exe"; Start-Sleep 12; $p=Wait $inst
Check "it replaced the installed program" ((Hash $inst) -eq (Hash $New)); Check "and runs from there" ($p.Id -ne $i.Id); Look $p
Clicks $p "installed new version"
Get-Process token-usage,notepad -EA SilentlyContinue | Stop-Process -Force
Say "$script:bad wrong"; exit 0
