# Signs the files in an ASCII Glow Windows release zip with the Certum cloud
# certificate. Log in to SimplySign Desktop first. Publishes nothing and
# leaves the input zip untouched.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\sign-windows.ps1 -Zip .\asciiglow-windows.zip
#
# Both input files come from the "asciiglow-windows-unsigned" artifact of the
# Windows release workflow; the .sha256 must be next to the zip.
# Result: signed\asciiglow-windows.zip and signed\asciiglow-windows.zip.sha256
param(
    [Parameter(Mandatory = $true)][string]$Zip,
    [string]$OutDir,
    [string]$Serial = '7f459536e09c227846b144b2294800ea',
    [string]$TimestampServer = 'http://time.certum.pl'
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

$Zip = (Resolve-Path -LiteralPath $Zip).Path
$name = Split-Path $Zip -Leaf

# 1. The zip must be the one GitHub built.
$expected = ((Get-Content -Raw -LiteralPath "$Zip.sha256").Trim() -split '\s+')[0]
$actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Zip).Hash
if ($actual -ne $expected) { throw "$name does not match its .sha256 file" }

# 2. The certificate shows up here while SimplySign Desktop is logged in.
$cert = Get-ChildItem Cert:\CurrentUser\My |
    Where-Object { $_.SerialNumber -eq $Serial -and $_.HasPrivateKey } | Select-Object -First 1
if (-not $cert) { throw 'Certificate not found. Log in to SimplySign Desktop as this Windows user, then try again.' }
Write-Host "Signing as: $($cert.Subject)"
Write-Host "Expires:    $($cert.NotAfter)"

$work = Join-Path ([IO.Path]::GetTempPath()) ("asciiglow-sign-" + [guid]::NewGuid())
try {
    # 3. Sign and check each file.
    [IO.Compression.ZipFile]::ExtractToDirectory($Zip, "$work\in")
    foreach ($f in $ToSign) {
        $p = Join-Path "$work\in" $f
        Set-AuthenticodeSignature -FilePath $p -Certificate $cert -HashAlgorithm SHA256 -TimestampServer $TimestampServer | Out-Null
        Assert-Signed $p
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

    # 5. Check the finished zip, then write its hash (same format as the
    #    workflow: lowercase, LF, no BOM; the in-app updater reads it).
    [IO.Compression.ZipFile]::ExtractToDirectory($out, "$work\check")
    foreach ($f in $ToSign) { Assert-Signed (Join-Path "$work\check" $f) }
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $out).Hash.ToLower()
    [IO.File]::WriteAllText("$out.sha256", "$hash  $name`n", (New-Object Text.UTF8Encoding($false)))
    Write-Host "Done: $out"
} finally {
    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
}
