# install-test.ps1 NEW OLD: the setup built here (NEW) over the released
# 0.4.0 (OLD), which installed for one account, then its uninstaller, then as
# SYSTEM on a clean computer, the way Maskrom Studio runs it. Needs an
# administrator on Windows arm64; for CI, it creates two accounts.
#
# SPDX-License-Identifier: GPL-2.0-only
param([string]$New, [string]$Old)
$ErrorActionPreference = 'Stop'
function Check($what, $ok) { if (-not $ok) { throw "FAILED: $what" }; Write-Host "ok: $what" }
function Wait-Until($what, $test) { for ($i = 0; $i -lt 60 -and -not (& $test); $i++) { Start-Sleep 1 }; Check $what (& $test) }

$t = 'C:\install-test'
New-Item -ItemType Directory -Force $t | Out-Null
Copy-Item $New "$t\new.exe"; Copy-Item $Old "$t\old.exe"

$name = 'Charsiu Desktop'
$dir = "$env:ProgramFiles\$name"
$exe = "$dir\charsiu-desktop.exe"
$entry = "Microsoft\Windows\CurrentVersion\Uninstall\$name"
$startMenu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\$name.lnk"

# Maskrom Studio reads this in the file to know that the setup is for the whole computer
$raw = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$t\new.exe"))
Check 'the setup asks for an administrator' $raw.Contains('level="requireAdministrator"')

# --- 0.4.0 in three accounts: this one, one that stays signed in, one that does not
$pw = "Aa1!$([guid]::NewGuid().ToString('N').Substring(0, 10))"
$sec = ConvertTo-SecureString $pw -AsPlainText -Force
# Start-Process hands down this account's environment, so the folders are set again
function As($user, $line) {
    $c = New-Object Management.Automation.PSCredential("$env:COMPUTERNAME\$user", $sec)
    $l = "C:\Users\$user\AppData\Local"
    Set-Content "$t\$user.cmd" "@set LOCALAPPDATA=$l", "@set APPDATA=C:\Users\$user\AppData\Roaming", "@set USERPROFILE=C:\Users\$user", "@set TEMP=$l\Temp", "@set TMP=$l\Temp", $line, '@exit /b %errorlevel%'
    $p = Start-Process "$env:WINDIR\System32\cmd.exe" "/c $t\$user.cmd" -Credential $c -LoadUserProfile -WorkingDirectory $t -PassThru
    $null = $p.Handle
    $p
}
$homes = @($env:USERPROFILE)
$sids = @{}
Start-Process "$t\old.exe" /S -Wait
foreach ($u in 'cs-in', 'cs-out') {
    $sids[$u] = (New-LocalUser $u -Password $sec).SID.Value
    Add-LocalGroupMember -SID S-1-5-32-545 -Member $u
    $p = As $u "start `"`" /wait $t\old.exe /S"; $p.WaitForExit()
    Write-Host "0.4.0 as ${u}: exit code $($p.ExitCode)"
    $homes += "C:\Users\$u"
}
foreach ($h in $homes) {
    Wait-Until "0.4.0 is in $h" { Test-Path "$h\AppData\Local\$name\uninstall.exe" }
    $d = "$h\AppData\Roaming\com.gahingwoo.charsiu-desktop"
    New-Item -ItemType Directory -Force $d, "$h\AppData\Local\charsiu\models" | Out-Null
    Set-Content "$d\settings.json" '{"theme":"dark"}'
    Set-Content "$d\kept.json" 'a chat'
    Set-Content "$h\AppData\Local\charsiu\models\m.gguf" 'a model'
}
$stay = As 'cs-in' 'ping -n 900 127.0.0.1 >nul'
function Test-Kept($h) {
    (Test-Path "$h\AppData\Roaming\com.gahingwoo.charsiu-desktop\settings.json") -and
    (Get-Content "$h\AppData\Roaming\com.gahingwoo.charsiu-desktop\kept.json") -eq 'a chat' -and
    (Get-Content "$h\AppData\Local\charsiu\models\m.gguf") -eq 'a model'
}
function Test-NoOldCopy($h) {
    $left = @("$h\AppData\Local\$name", "$h\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\$name.lnk", "$h\Desktop\$name.lnk") | Where-Object { Test-Path $_ }
    if ($left) { Write-Host "still there: $($left -join ', ')" }
    -not $left
}
Wait-Until 'cs-in is signed in' { Test-Path "Registry::HKEY_USERS\$($sids['cs-in'])\Software\$entry" }
Wait-Until 'cs-out is signed out' { [gc]::Collect(); -not (Test-Path "Registry::HKEY_USERS\$($sids['cs-out'])") }

# --- the upgrade, with this account's old copy open
$app = Start-Process "$env:LOCALAPPDATA\$name\charsiu-desktop.exe" -PassThru
Start-Sleep 5
$p = Start-Process "$t\new.exe" /S -Wait -PassThru
Check "the setup's exit code ($($p.ExitCode))" ($p.ExitCode -eq 0)
Check 'the program is in Program Files' (Test-Path $exe)
$e = Get-ItemProperty "HKLM:\SOFTWARE\$entry"
Check "the entry in HKLM ($($e.DisplayName) $($e.DisplayVersion), $($e.InstallLocation))" ($e.InstallLocation.Trim('"') -eq $dir)
Check 'the Start menu of all users' (Test-Path $startMenu)
Check 'the old program was closed' $app.HasExited
foreach ($h in $homes[0..1]) { Check "one copy left for $h" (Test-NoOldCopy $h); Check "the data of $h is kept" (Test-Kept $h) }
Check 'no entry left in HKCU' (-not (Test-Path "HKCU:\Software\$entry"))
Check 'no entry left for cs-in' (-not (Test-Path "Registry::HKEY_USERS\$($sids['cs-in'])\Software\$entry"))

# --- the account that was signed out: the app's first start there
Check 'cs-out still has its old copy' (Test-Path "$($homes[2])\AppData\Local\$name\charsiu-desktop.exe")
$null = As 'cs-out' "start `"`" `"$exe`""
Wait-Until 'one copy left for cs-out' { Test-NoOldCopy $homes[2] }
Check 'the data of cs-out is kept' (Test-Kept $homes[2])
Get-Process charsiu-desktop -ErrorAction SilentlyContinue | Stop-Process -Force

# --- the app runs and writes nothing beside itself
$p = Start-Process $exe -PassThru
Start-Sleep 15
Check 'the app runs' (-not $p.HasExited)
$files = (Get-ChildItem $dir -Recurse -Force).Name -join ' '
Check "nothing but the program in its folder ($files)" ($files -eq 'charsiu-desktop.exe uninstall.exe')
Stop-Process $p.Id -Force; Start-Sleep 3

# --- uninstall
Start-Process "$dir\uninstall.exe" /S -Wait
Wait-Until 'the uninstaller took the program, its entry and its shortcut' { -not (Test-Path $dir) -and -not (Test-Path "HKLM:\SOFTWARE\$entry") -and -not (Test-Path $startMenu) }
foreach ($h in $homes) { Check "the data of $h is kept" (Test-Kept $h) }

# --- as SYSTEM
Register-ScheduledTask 'install-test' -User 'S-1-5-18' -RunLevel Highest -Action (New-ScheduledTaskAction -Execute "$t\new.exe" -Argument '/S') | Out-Null
Start-ScheduledTask 'install-test'
Wait-Until 'SYSTEM installed it for the whole computer' { (Test-Path $exe) -and (Test-Path "HKLM:\SOFTWARE\$entry") -and (Test-Path $startMenu) -and (Get-ScheduledTask 'install-test').State -eq 'Ready' }
Check "its exit code" ((Get-ScheduledTaskInfo 'install-test').LastTaskResult -eq 0)
Get-Process ping -ErrorAction SilentlyContinue | Stop-Process -Force
