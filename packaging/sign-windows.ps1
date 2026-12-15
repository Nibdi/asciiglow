# Signs the files in an ASCII Glow Windows release zip with the Certum cloud
# certificate, then packs the signed program into asciiglow-setup.exe and signs
# that and its uninstaller. Needs Inno Setup 7. Log in to SimplySign Desktop first. Publishes nothing and
# leaves the input zip untouched.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\sign-windows.ps1 -Zip .\asciiglow-windows.zip
#
# All four input files come from the "asciiglow-windows-unsigned" artifact of the
# Windows release workflow: asciiglow-windows.zip, asciiglow-setup-files.zip and
# a .sha256 for each, in one folder.
# Result in signed\: asciiglow-windows.zip and asciiglow-setup.exe, each with a .sha256
param(
    [string]$Zip,
    [string]$OutDir,
    [string]$Serial = '7f459536e09c227846b144b2294800ea',
    [string]$TimestampServer = 'http://time.certum.pl',
    [string]$Iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe",
    # Used by this script itself: Inno Setup calls it for each file to sign.
    [string]$SignOne
)
$ErrorActionPreference = 'Stop'
# Set here, not in param(): Windows PowerShell 5.1 has no $PSScriptRoot there yet.
if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot 'signed' }
$ToSign = 'asciiglow.scr', 'install.ps1', 'uninstall.ps1'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Assert-Signed($path) {
    $s = Get-AuthenticodeSignature -LiteralPath $path
    if ($s.Status -ne 'Valid') { throw "$path signature is $($s.Status): $($s.StatusMessage)" }
    if ($s.SignerCertificate.SerialNumber -ne $Serial) { throw "$path is signed with another certificate" }
    if (-not $s.TimeStamperCertificate) { throw "$path has no timestamp" }
}

function Assert-Hash($path) {
    $expected = ((Get-Content -Raw -LiteralPath "$path.sha256").Trim() -split '\s+')[0]
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash
    if ($actual -ne $expected) { throw "$(Split-Path $path -Leaf) does not match its .sha256 file" }
}

# Same format as the workflow: lowercase, LF, no BOM; the in-app updater reads it.
function Write-Hash($path) {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLower()
    [IO.File]::WriteAllText("$path.sha256", "$hash  $(Split-Path $path -Leaf)`n", (New-Object Text.UTF8Encoding($false)))
}

function Invoke-Sign($path) {
    Set-AuthenticodeSignature -FilePath $path -Certificate $cert -HashAlgorithm SHA256 -TimestampServer $TimestampServer | Out-Null
    Assert-Signed $path
}

if (-not $SignOne) {
    if (-not $Zip) { throw 'Pass -Zip with the path of asciiglow-windows.zip' }
    $Zip = (Resolve-Path -LiteralPath $Zip).Path
    $name = Split-Path $Zip -Leaf
    $setupFiles = Join-Path (Split-Path $Zip) 'asciiglow-setup-files.zip'
    if (-not (Test-Path -LiteralPath $Iscc)) { throw "Inno Setup 7 was not found: $Iscc" }

    # 1. The zips must be the ones GitHub built.
    Assert-Hash $Zip
    Assert-Hash $setupFiles
}

# 2. The certificate shows up here while SimplySign Desktop is logged in.
$cert = Get-ChildItem Cert:\CurrentUser\My |
    Where-Object { $_.SerialNumber -eq $Serial -and $_.HasPrivateKey } | Select-Object -First 1
if (-not $cert) { throw 'Certificate not found. Log in to SimplySign Desktop as this Windows user, then try again.' }
if ($SignOne) {
    # Inno Setup's uninstaller has a name Windows does not see as a program: sign a copy.
    $copy = Join-Path ([IO.Path]::GetTempPath()) ("asciiglow-sign-" + [guid]::NewGuid() + '.exe')
    try {
        Copy-Item -LiteralPath $SignOne -Destination $copy
        Invoke-Sign $copy
        Copy-Item -Force -LiteralPath $copy -Destination $SignOne
    } finally { Remove-Item -Force -ErrorAction SilentlyContinue -LiteralPath $copy }
    exit 0
}
Write-Host "Signing as: $($cert.Subject)"
Write-Host "Expires:    $($cert.NotAfter)"

$work = Join-Path ([IO.Path]::GetTempPath()) ("asciiglow-sign-" + [guid]::NewGuid())
try {
    # 3. Sign and check each file.
    [IO.Compression.ZipFile]::ExtractToDirectory($Zip, "$work\in")
    foreach ($f in $ToSign) {
        $p = Join-Path "$work\in" $f
        Invoke-Sign $p
        Write-Host "Signed $f"
    }

    # 4. Swap only those files in a copy of the zip.
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $OutDir = (Resolve-Path -LiteralPath $OutDir).Path
    $out = Join-Path $OutDir $name
    if ($out -eq $Zip) { throw 'OutDir must not be the folder of the input zip' }
    Copy-Item -Force -LiteralPath $Zip -Destination $out
    $archive = [IO.Compression.ZipFile]::Open($out, 'Update')
    try {
        foreach ($f in $ToSign) {
            $archive.GetEntry($f).Delete()
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, (Join-Path "$work\in" $f), $f) | Out-Null
        }
    } finally { $archive.Dispose() }

    # 5. Check the finished zip, then write its hash.
    [IO.Compression.ZipFile]::ExtractToDirectory($out, "$work\check")
    foreach ($f in $ToSign) { Assert-Signed (Join-Path "$work\check" $f) }
    Write-Hash $out
    Write-Host "Done: $out"

    # 6. Pack the signed program into setup. Inno Setup signs the uninstaller and
    #    then setup itself by calling this script ($q is its way to write a quote).
    [IO.Compression.ZipFile]::ExtractToDirectory($setupFiles, "$work\setup")
    Copy-Item -LiteralPath "$work\in\asciiglow.scr" -Destination "$work\setup\asciiglow.exe"
    $version = (Get-Content -Raw -LiteralPath "$work\setup\version.txt").Trim()
    $sign = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File $q' + $PSCommandPath + '$q -Serial ' + $Serial + ' -TimestampServer ' + $TimestampServer + ' -SignOne $f'
    & $Iscc /Q "/DAppVersion=$version" /DSign "/Sasciiglow=$sign" "$work\setup\asciiglow-setup.iss"
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with code $LASTEXITCODE" }
    Assert-Signed "$work\setup\output\asciiglow-setup.exe"
    $setup = Join-Path $OutDir 'asciiglow-setup.exe'
    Copy-Item -Force -LiteralPath "$work\setup\output\asciiglow-setup.exe" -Destination $setup
    Write-Hash $setup
    Write-Host "Done: $setup ($version)"
} finally {
    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
}
