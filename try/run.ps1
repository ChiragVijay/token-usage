param([string]$Exe,[string]$Name)
$ErrorActionPreference="Continue"
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class U {
 [StructLayout(LayoutKind.Sequential)] public struct R{public int l,t,r,b;}
 public delegate bool EM(IntPtr m,IntPtr d,ref R r,IntPtr p);
 [DllImport("user32")] static extern bool EnumDisplayMonitors(IntPtr d,IntPtr c,EM f,IntPtr p);
 [DllImport("user32",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c,string t);
 [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32")] public static extern bool IsIconic(IntPtr h);
 [DllImport("user32")] public static extern bool IsZoomed(IntPtr h);
 [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32")] public static extern IntPtr MonitorFromWindow(IntPtr h,int f);
 [DllImport("user32")] public static extern bool PostMessageW(IntPtr h,int m,IntPtr w,IntPtr l);
 [DllImport("user32")] public static extern IntPtr SendMessageTimeoutW(IntPtr h,int m,IntPtr w,IntPtr l,int f,int ms,out IntPtr r);
 [DllImport("user32")] public static extern bool ShowWindowAsync(IntPtr h,int c);
 [DllImport("user32")] public static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int g,int f);
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] public struct DM{
  [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string dev; public ushort sv,dv,size,extra; public uint fields; public int px,py; public uint ori,fix; public short color,duplex,yres,tt,collate; [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string form; public ushort lp; public uint bpp,w,h,flags,freq,a,b,c,d,e,f,g,i;}
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string d,int m,ref DM x);
 [DllImport("user32",CharSet=CharSet.Unicode)] static extern int ChangeDisplaySettingsW(ref DM x,int f);
 public static string Mons(){var s=new List<string>();EnumDisplayMonitors(IntPtr.Zero,IntPtr.Zero,(IntPtr m,IntPtr d,ref R r,IntPtr p)=>{s.Add(String.Format("{0:x}[{1},{2},{3},{4}]",m.ToInt64(),r.l,r.t,r.r,r.b));return true;},IntPtr.Zero);return String.Join(" ",s);}
 public static string Modes(){var s=new HashSet<string>();var x=new DM();x.size=(ushort)Marshal.SizeOf(typeof(DM));for(int i=0;EnumDisplaySettingsW(null,i,ref x);i++)s.Add(x.w+"x"+x.h);return String.Join(" ",s);}
 public static int Mode(uint w,uint h){var x=new DM();x.size=(ushort)Marshal.SizeOf(typeof(DM));EnumDisplaySettingsW(null,-1,ref x);x.w=w;x.h=h;x.fields=0x180000;return ChangeDisplaySettingsW(ref x,0);}
}
"@
function W { [U]::FindWindowW("Zed::Window","Token Usage") }
function State($what){ $h=W; $r=New-Object U+R; [void][U]::GetWindowRect($h,[ref]$r)
 "{0} | {1,-42} visible={2} min={3} max={4} front={5} rect={6},{7},{8},{9} winmon={10:x} mons={11}" -f $Name,$what,[U]::IsWindowVisible($h),[U]::IsIconic($h),[U]::IsZoomed($h),([U]::GetForegroundWindow() -eq $h),$r.l,$r.t,$r.r,$r.b,[U]::MonitorFromWindow($h,0).ToInt64(),[U]::Mons() | Write-Host }
function Second { Start-Process $inst; Start-Sleep 2 }
function Hide { [void][U]::PostMessageW((W),0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 1 }
$inst="$env:LOCALAPPDATA\Token Usage\token-usage.exe"
Get-Process token-usage -EA SilentlyContinue | Stop-Process -Force; Start-Sleep 1
New-Item -ItemType Directory -Force (Split-Path $inst) | Out-Null; Copy-Item $Exe $inst -Force
$d="$env:RUNNER_TEMP\data-$Name"; New-Item -ItemType Directory -Force $d | Out-Null
Set-Content "$d\settings.json" '{"online":false}'; Set-Content "$d\window.json" '{"x":60,"y":60,"width":700,"height":600}'
$env:TOKEN_USAGE_DATA_DIR=$d
Start-Process $inst; foreach($i in 1..20){ if((W) -ne 0){break}; Start-Sleep 1 }; Start-Sleep 3
State "started"
$v=Get-PnpDevice -Class Display -Status OK -EA SilentlyContinue
$flips=@{
 "mode"={ $x=[U]::Mode(1280,720); Start-Sleep 1; Write-Host "   mode result $x"; State "   during"; [void][U]::Mode($script:w0,$script:h0) }
 "device"={ $v | Disable-PnpDevice -Confirm:$false; Start-Sleep 2; State "   during"; $v | Enable-PnpDevice -Confirm:$false }
}
$cur=[System.Windows.Forms.Screen]
Add-Type -AssemblyName System.Windows.Forms; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $w0=$b.Width; $h0=$b.Height
Write-Host "screen $w0 x $h0; display devices: $($v.FriendlyName); modes $([U]::Modes())"
foreach($f in "mode","device"){
 Hide; State "$f hidden, before"; & $flips[$f]; Start-Sleep 2; State "$f hidden, AFTER"
 Second; State "$f then opened again"
 [void][U]::ShowWindowAsync((W),6); Start-Sleep 1; State "$f minimized, before"; & $flips[$f]; Start-Sleep 2; State "$f minimized, AFTER"
 Second; [void][U]::ShowWindowAsync((W),3); Start-Sleep 1; State "$f maximized, before"; & $flips[$f]; Start-Sleep 2; State "$f maximized, AFTER"
 [void][U]::ShowWindowAsync((W),9); Start-Sleep 1; & $flips[$f]; Start-Sleep 2; State "$f normal open, AFTER"
}
# A hidden window whose screen is gone: put it where no screen is, then open it.
Hide; [void][U]::SetWindowPos((W),[IntPtr]::Zero,5000,300,0,0,0x15); Start-Sleep 1; State "hidden, off every screen"
Second; State "opened again from there"
$t=[U]::FindWindowW("tray_icon_app",$null); Write-Host "tray $t"
Hide; State "hidden before tray menu"
foreach($id in 1000,1001){ if(-not [U]::IsWindowVisible((W))){ [void][U]::PostMessageW($t,0x111,[IntPtr]$id,[IntPtr]::Zero); Start-Sleep 2; State "tray menu command $id" } }
Write-Host "alive: $([bool](Get-Process token-usage -EA SilentlyContinue))"
Get-Process token-usage -EA SilentlyContinue | Stop-Process -Force
exit 0
