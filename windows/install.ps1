# ASCII Glow: install for the current Windows user.
# Run install.cmd (or: powershell -ExecutionPolicy Bypass -File install.ps1).
# Undo everything with uninstall.cmd.

$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\asciiglow'
$Scr        = Join-Path $InstallDir 'asciiglow.scr'
$Exe        = Join-Path $InstallDir 'asciiglow.exe'
$MediaDir   = Join-Path $env:USERPROFILE 'Pictures\Screensaver'
$CacheDir   = Join-Path $env:LOCALAPPDATA 'asciiglow'
$StateFile  = Join-Path $CacheDir 'install-state.json'
$ConfigFile = Join-Path $env:APPDATA 'asciiglow\config.toml'
$Shortcut   = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\ASCII Glow Settings.lnk'
$DesktopKey = 'HKCU:\Control Panel\Desktop'
$DefaultBlankMinutes = 30

# Tell the running session about the new screensaver settings (the registry
# alone is only read at sign-in).
Add-Type -Namespace AsciiGlow -Name Spi -MemberDefinition '[DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, System.IntPtr c, uint d);'
function Update-ScreenSaverSession($active, $timeoutSecs) {
    # SPI_SETSCREENSAVETIMEOUT 0x0F, SPI_SETSCREENSAVEACTIVE 0x11, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE = 3
    if ("$timeoutSecs" -ne '') { [AsciiGlow.Spi]::SystemParametersInfo(0x0F, [uint32]$timeoutSecs, [IntPtr]::Zero, 3) | Out-Null }
    if ("$active" -ne '') { [AsciiGlow.Spi]::SystemParametersInfo(0x11, [uint32]$active, [IntPtr]::Zero, 3) | Out-Null }
}

# Our screensaver or settings window, if running (a .scr may not be named
# plain "asciiglow" in the process list).
function Stop-AsciiGlow {
    Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path -like "$InstallDir\*" } | Stop-Process -Force
    Get-Process -Name 'asciiglow' -ErrorAction SilentlyContinue | Stop-Process -Force
}

# Lock on close (ScreenSaverIsSecure): 0x77 = SPI_SETSCREENSAVESECURE.
function Update-ScreenSaverSecure($on) {
    [AsciiGlow.Spi]::SystemParametersInfo(0x77, [uint32]$on, [IntPtr]::Zero, 3) | Out-Null
}

function Get-RegValue($name) {
    $v = Get-ItemProperty -Path $DesktopKey -Name $name -ErrorAction SilentlyContinue
    if ($null -eq $v) { return '' }
    return [string]$v.$name
}

# AC display-off seconds of a power scheme. powercfg's labels are translated,
# so take the second to last hex value (AC comes before DC).
function Get-DisplayOffAc($scheme) {
    $out = powercfg /query $scheme SUB_VIDEO VIDEOIDLE
    $hex = @($out | ForEach-Object { if ($_ -match '0x([0-9a-fA-F]+)\s*$') { [Convert]::ToUInt32($Matches[1], 16) } })
    if ($hex.Count -lt 2) { throw "Could not read the display-off time from powercfg." }
    return [int64]$hex[$hex.Count - 2]
}

function Get-ActiveScheme {
    $out = powercfg /getactivescheme
    if ("$out" -match '([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})') { return $Matches[1] }
    throw "Could not find the active power scheme."
}

# Enter keeps the suggestion, a number sets it, 0 leaves it as is.
# Returns minutes, or 0 for "leave as is".
function Ask-Minutes($prompt, $suggested) {
    while ($true) {
        $a = Read-Host "$prompt [Enter = $suggested, 0 = leave as is]"
        if ($a -eq '') { return [int]$suggested }
        $n = 0
        if ([int]::TryParse($a.Trim(), [ref]$n) -and $n -ge 0 -and $n -le 1440) { return $n }
        Write-Host "  Type a number of minutes (0 to 1440), or press Enter."
    }
}

function Format-Minutes($seconds) {
    if ($null -eq $seconds -or "$seconds" -eq '') { return 'not set' }
    if ([int64]$seconds -eq 0) { return 'never' }
    return "$([math]::Round([int64]$seconds / 60)) min"
}

Write-Host ''
Write-Host 'ASCII Glow install'
Write-Host '==================='
Write-Host ''

# 1. Copy the screensaver.
$source = Join-Path $PSScriptRoot 'asciiglow.scr'
if (-not (Test-Path $source)) {
    # Built from source: windows\..\target\release\asciiglow.exe
    $source = Join-Path $PSScriptRoot '..\target\release\asciiglow.exe'
}
if (-not (Test-Path $source)) {
    Write-Host "asciiglow.scr was not found next to this script. Download the release zip, or build with: cargo build --release"
    exit 1
}
Stop-AsciiGlow
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Force $source $Scr
# A downloaded zip marks files as from the internet; Windows may then warn
# each time the screensaver starts.
Unblock-File -Path $Scr -ErrorAction SilentlyContinue
# Windows always starts a .scr with /s, even from a shortcut, so the Start
# menu entry needs an .exe name. A hard link is the same file, no extra space.
Remove-Item -Force -ErrorAction SilentlyContinue $Exe
try { New-Item -ItemType HardLink -Path $Exe -Target $Scr | Out-Null }
catch { Copy-Item -Force $Scr $Exe }
New-Item -ItemType Directory -Force -Path $MediaDir | Out-Null
Write-Host "Copied the screensaver to $Scr"
Write-Host ''

# 2. ffmpeg (videos only; pictures work without it).
$wingetFfmpeg = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\ffmpeg.exe'
$ffmpegNote = 'ffmpeg found.'
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue) -and -not (Test-Path $wingetFfmpeg)) {
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        $a = Read-Host "ffmpeg isn't installed. It's needed for videos (pictures work without it).`nInstall it now with winget? [Y/n]"
        if ($a -eq '' -or $a -match '^[Yy]') {
            winget install -e --id Gyan.FFmpeg
            if ($LASTEXITCODE -eq 0) { $ffmpegNote = 'ffmpeg installed with winget.' }
            else { $ffmpegNote = 'ffmpeg install did not finish. Videos are skipped until ffmpeg is installed; pictures work.' }
        } else {
            $ffmpegNote = 'ffmpeg skipped. Videos are skipped until ffmpeg is installed; pictures work.'
        }
    } else {
        $ffmpegNote = "ffmpeg isn't installed and winget isn't available to install it. Get it from https://ffmpeg.org/download.html. Videos are skipped until then; pictures work."
    }
    Write-Host $ffmpegNote
    Write-Host ''
}

# 3. Save the current values once, so uninstall can put them back.
$scheme = Get-ActiveScheme
$state = $null
if (Test-Path $StateFile) {
    $state = (Get-Content -Raw -Encoding UTF8 $StateFile).TrimStart([char]0xFEFF) | ConvertFrom-Json
    $saved = $state.scheme
    try { Get-DisplayOffAc $saved | Out-Null; $scheme = $saved }
    catch {
        # The power plan install changed is gone: start over on the active one.
        $state.scheme = $scheme
        $state.prev.display_off_ac = Get-DisplayOffAc $scheme
        $state.ours.display_off_ac = $null
    }
}
$nowScr     = Get-RegValue 'SCRNSAVE.EXE'
$nowActive  = Get-RegValue 'ScreenSaveActive'
$nowTimeout = Get-RegValue 'ScreenSaveTimeOut'
$nowDisplay = Get-DisplayOffAc $scheme
$nowSecure  = Get-RegValue 'ScreenSaverIsSecure'
if ($null -eq $state) {
    $state = [ordered]@{
        version = 1
        scheme  = $scheme
        prev    = [ordered]@{ scrnsave = $nowScr; active = $nowActive; timeout = $nowTimeout; display_off_ac = $nowDisplay; secure = $nowSecure }
        ours    = [ordered]@{ scrnsave = ''; timeout = ''; display_off_ac = $null; secure = '' }
    }
} elseif ($null -eq $state.prev.secure) {
    # Saved by an install from before the lock question.
    $state.prev | Add-Member -NotePropertyName secure -NotePropertyValue $nowSecure
    $state.ours | Add-Member -NotePropertyName secure -NotePropertyValue ''
}

# 4. Timings: say what will change, show the current value, let the user choose.
Write-Host 'This install changes three Windows settings for your user:'
Write-Host '  - the screensaver wait time (Windows screensaver settings)'
Write-Host '  - when the display turns off (power plan, when plugged in)'
Write-Host '  - whether the lock screen shows when the screensaver closes'
Write-Host 'Uninstall puts back the values you have now.'
Write-Host ''
Write-Host "Screensaver wait time. Now: $(Format-Minutes $nowTimeout)."
$waitMin = Ask-Minutes 'Minutes without input before the screensaver starts' 5
if ($waitMin -gt 0) { $waitSecs = $waitMin * 60 }
elseif ($nowTimeout -ne '') { $waitSecs = [int64]$nowTimeout }
else { $waitSecs = 600 }
Write-Host ''
$suggestDisplay = [math]::Round($waitSecs / 60) + $DefaultBlankMinutes
Write-Host "Display off. Now: $(Format-Minutes $nowDisplay). Suggested: wait time + $DefaultBlankMinutes min of screensaver."
Write-Host '(Saving in ASCII Glow Settings keeps this in step with "Blank after".)'
$displayMin = Ask-Minutes 'Minutes without input before the display turns off' $suggestDisplay
Write-Host ''
$lockNow = ($nowSecure -eq '1')
if ($lockNow) { $lockHint = '[Y/n]'; $lockWord = 'on' } else { $lockHint = '[y/N]'; $lockWord = 'off' }
Write-Host "Lock screen when the screensaver closes (needs your password or PIN). Now: $lockWord."
$a = Read-Host "Show the lock screen when it closes? $lockHint"
if ($a -match '^[Yy]') { $lock = $true } elseif ($a -match '^[Nn]') { $lock = $false } else { $lock = $lockNow }
Write-Host ''

# 5. Apply.
$shortScr = $Scr
try { $shortScr = (New-Object -ComObject Scripting.FileSystemObject).GetFile($Scr).ShortPath } catch { }
Set-ItemProperty -Path $DesktopKey -Name 'SCRNSAVE.EXE' -Value $shortScr
Set-ItemProperty -Path $DesktopKey -Name 'ScreenSaveActive' -Value '1'
Set-ItemProperty -Path $DesktopKey -Name 'ScreenSaveTimeOut' -Value ([string]$waitSecs)
Update-ScreenSaverSession 1 $waitSecs
if ($lock) { $secure = '1' } else { $secure = '0' }
Set-ItemProperty -Path $DesktopKey -Name 'ScreenSaverIsSecure' -Value $secure
Update-ScreenSaverSecure ([int]$secure)
$state.ours.secure = $secure
$state.ours.scrnsave = $shortScr
$state.ours.timeout = [string]$waitSecs
if ($displayMin -gt 0) {
    $displaySecs = $displayMin * 60
    powercfg /setacvalueindex $scheme SUB_VIDEO VIDEOIDLE $displaySecs
    powercfg /setactive SCHEME_CURRENT
    $state.ours.display_off_ac = $displaySecs
}
# 0 = leave as is: a value set by an earlier install stays recorded, so
# uninstall still puts the original back.
New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
# Plain UTF-8 without a BOM.
[IO.File]::WriteAllText($StateFile, ($state | ConvertTo-Json -Depth 4))

# 6. Start menu shortcut to the settings.
$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($Shortcut)
$lnk.TargetPath = $Exe
$lnk.Arguments = '/c'
$lnk.WorkingDirectory = $InstallDir
$lnk.Description = 'ASCII Glow settings'
$lnk.IconLocation = "$Exe,0"
$lnk.Save()

# 7. Summary.
Write-Host 'Done. What changed:'
Write-Host "  - Screensaver: ASCII Glow ($Scr)"
Write-Host "  - Screensaver wait time: $(Format-Minutes $waitSecs)"
if ($displayMin -gt 0) { Write-Host "  - Display off after: $displayMin min (power plan $scheme)" }
else { Write-Host '  - Display off: left as it was' }
if ($lock) { Write-Host '  - Lock screen when it closes: on' } else { Write-Host '  - Lock screen when it closes: off' }
Write-Host "  - Start menu: ASCII Glow Settings"
Write-Host "  - $ffmpegNote"
Write-Host ''
Write-Host "Your pictures and videos go in $MediaDir (until then it plays the built-in example clips)"
Write-Host "Settings are saved in $ConfigFile"
Write-Host 'Change the wait time or lock later in ASCII Glow Settings, Screensaver page.'
Write-Host 'Run uninstall.cmd to undo all of this.'
