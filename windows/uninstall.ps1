# ASCII Glow: uninstall for the current Windows user.
# Puts back the settings install.ps1 changed, unless you changed them since.

$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\asciiglow'
$CacheDir   = Join-Path $env:LOCALAPPDATA 'asciiglow'
$StateFile  = Join-Path $CacheDir 'install-state.json'
$ConfigDir  = Join-Path $env:APPDATA 'asciiglow'
$Shortcut   = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\ASCII Glow Settings.lnk'
$DesktopKey = 'HKCU:\Control Panel\Desktop'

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

function Update-ScreenSaverSecure($on) {
    [AsciiGlow.Spi]::SystemParametersInfo(0x77, [uint32]$on, [IntPtr]::Zero, 3) | Out-Null
}

function Get-RegValue($name) {
    $v = Get-ItemProperty -Path $DesktopKey -Name $name -ErrorAction SilentlyContinue
    if ($null -eq $v) { return '' }
    return [string]$v.$name
}

# Put a registry value back: an empty saved value means it did not exist.
function Restore-RegValue($name, $prev, $ours, $label) {
    $now = Get-RegValue $name
    if ($now -ne $ours) {
        Write-Host "  - $label`: left as you set it"
        return
    }
    if ($prev -eq '') { Remove-ItemProperty -Path $DesktopKey -Name $name -ErrorAction SilentlyContinue }
    else { Set-ItemProperty -Path $DesktopKey -Name $name -Value $prev }
    Write-Host "  - $label`: put back"
}

function Get-DisplayOffAc($scheme) {
    $out = powercfg /query $scheme SUB_VIDEO VIDEOIDLE
    $hex = @($out | ForEach-Object { if ($_ -match '0x([0-9a-fA-F]+)\s*$') { [Convert]::ToUInt32($Matches[1], 16) } })
    if ($hex.Count -lt 2) { return $null }
    return [int64]$hex[$hex.Count - 2]
}

Write-Host ''
Write-Host 'ASCII Glow uninstall'
Write-Host '====================='
Write-Host ''

Stop-AsciiGlow

# Installed with asciiglow-setup.exe: its own uninstaller does all of this.
$entry = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\asciiglow_is1' -ErrorAction SilentlyContinue
if ($entry) {
    $unins = "$($entry.UninstallString)".Trim('"')
    if ($unins -and (Test-Path -LiteralPath $unins)) {
        Write-Host 'Starting the uninstaller. You can also find it in Windows Settings, Apps.'
        Start-Process -FilePath $unins -Wait
        exit 0
    }
}

if (Test-Path $StateFile) {
    $state = (Get-Content -Raw -Encoding UTF8 $StateFile).TrimStart([char]0xFEFF) | ConvertFrom-Json
    Write-Host 'Settings:'
    Restore-RegValue 'SCRNSAVE.EXE' $state.prev.scrnsave $state.ours.scrnsave 'Screensaver'
    Restore-RegValue 'ScreenSaveTimeOut' $state.prev.timeout $state.ours.timeout 'Screensaver wait time'
    if ("$($state.ours.secure)" -ne '') {
        Restore-RegValue 'ScreenSaverIsSecure' "$($state.prev.secure)" $state.ours.secure 'Lock screen when it closes'
        Update-ScreenSaverSecure ([int]("0" + (Get-RegValue 'ScreenSaverIsSecure')))
    }
    # ScreenSaveActive follows the screensaver: only when ours was put back.
    if ((Get-RegValue 'SCRNSAVE.EXE') -eq $state.prev.scrnsave -and $state.prev.active -ne '') {
        Set-ItemProperty -Path $DesktopKey -Name 'ScreenSaveActive' -Value $state.prev.active
        Update-ScreenSaverSession $state.prev.active (Get-RegValue 'ScreenSaveTimeOut')
    } else {
        Update-ScreenSaverSession '' (Get-RegValue 'ScreenSaveTimeOut')
    }
    if ($null -eq $state.ours.display_off_ac) {
        Write-Host '  - Display off: not changed by install'
    } elseif ((Get-DisplayOffAc $state.scheme) -ne [int64]$state.ours.display_off_ac) {
        Write-Host '  - Display off: left as you set it'
    } else {
        powercfg /setacvalueindex $state.scheme SUB_VIDEO VIDEOIDLE $state.prev.display_off_ac
        powercfg /setactive SCHEME_CURRENT
        Write-Host '  - Display off: put back'
    }
    Remove-Item -Force $StateFile
} else {
    Write-Host "No install record found ($StateFile), so the old values cannot be put back."
    $cur = Get-RegValue 'SCRNSAVE.EXE'
    # Install writes the 8.3 short path, e.g. ...\ASCIIG~1\ASCIIG~1.SCR
    if ($cur -like '*asciiglow*.scr' -or $cur -like '*\ASCIIG~*\ASCIIG~*.SCR') {
        # Do not leave Windows pointing at a screensaver that is about to be deleted.
        Remove-ItemProperty -Path $DesktopKey -Name 'SCRNSAVE.EXE' -ErrorAction SilentlyContinue
        Set-ItemProperty -Path $DesktopKey -Name 'ScreenSaveActive' -Value '0'
        Update-ScreenSaverSession 0 ''
        Write-Host '  - Screensaver: set to none'
    }
}

Remove-Item -Force -ErrorAction SilentlyContinue $Shortcut
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $InstallDir
Write-Host '  - Start menu shortcut and program removed'
Write-Host ''
Write-Host 'Kept (delete by hand if you want):'
Write-Host "  - settings: $ConfigDir"
Write-Host "  - cache and log: $CacheDir"
Write-Host "  - your pictures and videos: $env:USERPROFILE\Pictures\Screensaver"
