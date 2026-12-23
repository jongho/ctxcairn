# Usage: windows.ps1 <-setup.exe> <.msi>
# Installs each, then checks that the preview app is offered for its files, that default apps stay as they were, that
# files reach it, and that uninstalling leaves nothing behind.
param([string]$Setup, [string]$Msi)
$ErrorActionPreference = "Stop"
# msiexec takes a path with forward slashes for options, so both are made absolute first.
$Setup = (Resolve-Path $Setup).Path; $Msi = (Resolve-Path $Msi).Path
$out = Join-Path $env:RUNNER_TEMP "preview"; New-Item -ItemType Directory -Force $out | Out-Null
$script:failed = 0
function Check($name, $ok) { if ($ok) { "PASS $name" } else { "FAIL $name"; $script:failed = 1 } }

Add-Type -TypeDefinition @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Assoc {
  [ComImport, Guid("973810ae-9599-4b88-9e4d-6ee98c9552da"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IEnumAssocHandlers { [PreserveSig] int Next(int n, out IAssocHandler h, out int got); }
  [ComImport, Guid("f04061ac-1659-4a3f-a954-775aa57fc083"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IAssocHandler { [PreserveSig] int GetName([MarshalAs(UnmanagedType.LPWStr)] out string s); [PreserveSig] int GetUIName([MarshalAs(UnmanagedType.LPWStr)] out string s); }
  [DllImport("shell32", CharSet = CharSet.Unicode)] static extern int SHAssocEnumHandlers(string ext, int filter, out IEnumAssocHandlers e);
  [DllImport("shlwapi", CharSet = CharSet.Unicode)] static extern int AssocQueryStringW(int flags, int str, string assoc, string extra, StringBuilder o, ref int n);
  public static string[] Offered(string ext) {
    var r = new List<string>(); IEnumAssocHandlers e; if (SHAssocEnumHandlers(ext, 0, out e) != 0) return r.ToArray();
    IAssocHandler h; int got; while (e.Next(1, out h, out got) == 0 && got == 1) { string s, u; h.GetName(out s); h.GetUIName(out u); r.Add(u + " | " + s); } return r.ToArray();
  }
  public static string Default(string ext) { int n = 1024; var b = new StringBuilder(n); return AssocQueryStringW(0, 2, ext, null, b, ref n) == 0 ? b.ToString() : ""; }
}
"@

$exts = ".png",".jpg",".svg",".heic",".pdf",".docx",".hwp",".hwpx",".ttf",".md",".html",".json",".yaml",".xml",".txt",".log",".rs",".py",".ts",".tsx",".css",".js",".go",".toml",".bat",".ps1",".java",".sh"
function Defaults { $d = @{}; foreach ($e in $exts) { $d[$e] = [Assoc]::Default($e) }; $d }
function Shot($name) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $b.Width, $b.Height
  [Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size); $i.Save((Join-Path $out $name))
}

$work = Join-Path $env:RUNNER_TEMP "files"; New-Item -ItemType Directory -Force $work | Out-Null
Copy-Item src-tauri/icons/128x128.png "$work/picture.png"
Copy-Item src-preview/src/main.rs "$work/code file.rs"
$hangul = [string][char]0xD55C + [char]0xAE00 + ".md"
Set-Content -Encoding utf8 (Join-Path $work $hangul) "# Title`n`n![p](picture.png)"

function Verify($label, $dir, $before) {
  "== $label in $dir"
  Check "$label installs both programs" ((Test-Path "$dir\ctxcairn-app.exe") -and (Test-Path "$dir\ctxcairn-preview.exe"))
  $not = $exts | Where-Object { -not ([Assoc]::Offered($_) -match "ctxcairn-preview") }
  "not offered: $not"; [Assoc]::Offered(".png") + [Assoc]::Offered(".rs") | ForEach-Object { "  $_" }
  Check "$label offers it for every file" (-not $not)
  $after = Defaults
  $taken = $exts | Where-Object { $before[$_] -and $before[$_] -notmatch "OpenWith\.exe" -and $before[$_] -ne $after[$_] }
  foreach ($e in $taken) { "taken over: $e $($before[$e]) -> $($after[$e])" }
  Check "$label leaves default apps alone" (-not $taken)

  $log = Join-Path $out "$label.log"; $env:CTXCAIRN_TRACE = "1"
  $p = Start-Process "$dir\ctxcairn-preview.exe" "`"$work\picture.png`"" -PassThru -RedirectStandardError $log
  Start-Sleep 15; Shot "$label-1.png"
  $q = Start-Process "$dir\ctxcairn-preview.exe" "`"$work\code file.rs`" `"$work\$hangul`"" -PassThru
  Start-Sleep 10; Shot "$label-2.png"
  Check "$label second start hands over and ends" $q.HasExited
  $text = Get-Content -Encoding utf8 $log; $text | ForEach-Object { "  $_" }
  Check "$label opens a picture" ($text -match "file_open picture.png image")
  Check "$label opens code from a second start" ($text -match "file_open code file.rs text")
  Check "$label renders a document with a Hangul name" ($text -match "file_open $hangul image")
  Check "$label runs one process" (@(Get-Process ctxcairn-preview).Count -eq 1)
  # The main app beside it takes a file.
  $mainLog = Join-Path $out "$label-main.log"
  $m = Start-Process "$dir\ctxcairn-app.exe" "`"$work\$hangul`"" -PassThru -RedirectStandardError $mainLog
  Start-Sleep 20; Shot "$label-3.png"
  Check "$label main app opens a file" ((Get-Content $mainLog) -match "rpc md_render ok")
  # A second start with a file hands it to the running app and ends; a plain one is a window of its own.
  $second = Start-Process "$dir\ctxcairn-app.exe" "`"$work\code file.rs`"" -PassThru; Start-Sleep 12
  Check "$label second start with a file ends" $second.HasExited
  Check "$label running main app opens that file" ((Get-Content $mainLog) -match "rpc path_inside ok")
  Check "$label no second app stays" (@(Get-Process ctxcairn-app).Count -eq 1)
  Start-Process "$dir\ctxcairn-app.exe"; Start-Sleep 15
  Check "$label plain second start is a window of its own" (@(Get-Process ctxcairn-app).Count -eq 2)
  Get-Process ctxcairn-app, ctxcairn-preview -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
}
function Gone($label, $dir) {
  Check "$label uninstall removes the program" (-not (Test-Path "$dir\ctxcairn-preview.exe"))
  $left = foreach ($r in "HKCU:", "HKLM:") { foreach ($k in @("Applications\ctxcairn-preview.exe")) { if (Test-Path "$r\Software\Classes\$k") { "$r $k" } }
  }
  "left: $left"
  Check "$label uninstall removes the registration" (-not $left)
}

$before = Defaults
Start-Process $Setup "/S" -Wait; Start-Sleep 5
$dir = "$env:LOCALAPPDATA\CtxCairn"
Verify "nsis" $dir $before
# Installed again over itself, as an update is, with the preview app open.
$p = Start-Process "$dir\ctxcairn-preview.exe" -PassThru; Start-Sleep 5
Start-Process $Setup "/S" -Wait; Start-Sleep 3
Check "nsis installs over an open preview app" ((Get-Item "$dir\ctxcairn-preview.exe").Length -gt 0 -and $p.HasExited)
Start-Process "$dir\uninstall.exe" "/S" -Wait; Start-Sleep 10
Gone "nsis" $dir

$i = Start-Process msiexec "/i `"$Msi`" /qn /l*v `"$out\msi.txt`"" -Wait -PassThru; "msiexec $($i.ExitCode)"
# The .msi goes where the setup program had put the app, if that left its folder in the registry.
$dir = "$env:ProgramFiles\CtxCairn", "$env:LOCALAPPDATA\CtxCairn" | Where-Object { Test-Path "$_\ctxcairn-app.exe" } | Select-Object -First 1
Verify "msi" $dir $before
Start-Process msiexec "/x `"$Msi`" /qn" -Wait; Start-Sleep 3
Gone "msi" $dir
exit $script:failed
