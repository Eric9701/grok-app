# Compile headless Tabularis with Strawberry Perl and the MSVC environment.
# Git Bash must not launch this build: its /usr/bin/perl lacks Locale::Maketext::Simple
# and OpenSSL's Configure then exits 2.
param(
  [Parameter(Mandatory = $true)][string]$Src,
  [Parameter(Mandatory = $true)][string]$Dest
)
$ErrorActionPreference = "Stop"

$perlBin = "C:\Strawberry\perl\bin"
$perlExe = Join-Path $perlBin "perl.exe"
if (-not (Test-Path $perlExe)) {
  throw "Strawberry Perl is missing at $perlExe"
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) {
  throw "Visual Studio C++ tools were not found"
}
$vcvars = Join-Path $vs "VC\Auxiliary\Build\vcvars64.bat"
cmd /c "`"$vcvars`" >nul && set" | ForEach-Object {
  if ($_ -match "^(.*?)=(.*)$") {
    $name = $Matches[1]
    if ($name -match '^[A-Za-z_][A-Za-z0-9_()]*$') {
      [System.Environment]::SetEnvironmentVariable($name, $Matches[2], "Process")
    }
  }
}

$nasmBin = "C:\Program Files\NASM"
$front = @($perlBin)
if (Test-Path (Join-Path $nasmBin "nasm.exe")) {
  $front += $nasmBin
}
$rest = $env:Path -split ";" | Where-Object {
  $_ -and ($_ -notmatch "\\Git\\usr\\bin") -and ($_ -notmatch "\\Strawberry\\perl\\bin") -and ($_ -ne $nasmBin)
}
$env:Path = ($front + $rest) -join ";"

$found = (Get-Command perl).Source
Write-Host "using perl: $found"
if ($found -notlike "*\Strawberry\perl\bin\perl.exe") {
  throw "OpenSSL would be configured by $found"
}
& $perlExe -MLocale::Maketext::Simple -e "print qq{perl modules ok`n}"
if ($LASTEXITCODE -ne 0) {
  throw "Strawberry Perl cannot load Locale::Maketext::Simple"
}

Set-Location (Join-Path $Src "src-tauri")
cargo build --release --locked --no-default-features --features embed-web-ui
if ($LASTEXITCODE -ne 0) {
  exit $LASTEXITCODE
}
$built = Join-Path (Get-Location) "target\release\tabularis.exe"
if (-not (Test-Path $built)) {
  throw "Tabularis binary missing at $built"
}
New-Item -ItemType Directory -Force -Path $Dest | Out-Null
Copy-Item -Force $built (Join-Path $Dest "tabularis.exe")
