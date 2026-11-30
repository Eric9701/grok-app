# Compile headless Tabularis with Strawberry Perl and the MSVC environment.
# Importing `vcvars64.bat && set` into PowerShell corrupts PATH and PATHEXT,
# so `Get-Command perl` cannot see perl.exe. cargo must run in the same cmd
# process that called vcvars, with Strawberry ahead of Git's perl.
param(
  [Parameter(Mandatory = $true)][string]$Src,
  [Parameter(Mandatory = $true)][string]$Dest
)
$ErrorActionPreference = "Stop"

$perlExe = "C:\Strawberry\perl\bin\perl.exe"
if (-not (Test-Path $perlExe)) {
  throw "Strawberry Perl is missing at $perlExe"
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) {
  throw "Visual Studio C++ tools were not found"
}
$vcvars = Join-Path $vs "VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
  throw "vcvars64.bat is missing at $vcvars"
}

$srcTauri = Join-Path $Src "src-tauri"
$destExe = Join-Path $Dest "tabularis.exe"
New-Item -ItemType Directory -Force -Path $Dest | Out-Null

$prefix = "C:\Strawberry\perl\bin"
$nasm = "C:\Program Files\NASM\nasm.exe"
if (Test-Path $nasm) {
  $prefix = "$prefix;C:\Program Files\NASM"
}

$cmdPath = Join-Path $env:TEMP "build-tabularis-windows.cmd"
$cmd = @"
@echo off
setlocal EnableExtensions
call "$vcvars"
if errorlevel 1 exit /b 1
set "PATH=%PATH:C:\Program Files\Git\usr\bin;=%"
set "PATH=%PATH:C:\Program Files\Git\usr\bin=%"
set "PATH=$prefix;%PATH%"
echo PATH head: %PATH:~0,240%
for /f "delims=" %%P in ('where perl') do (
  echo using perl: %%P
  echo %%P | findstr /I /C:"\Strawberry\perl\bin\perl.exe" >nul
  if errorlevel 1 (
    echo OpenSSL would be configured by %%P
    exit /b 1
  )
  goto :perl_ok
)
echo perl was not found on PATH
exit /b 1
:perl_ok
"$perlExe" -MLocale::Maketext::Simple -e "exit 0"
if errorlevel 1 (
  echo Strawberry Perl cannot load Locale::Maketext::Simple
  exit /b 1
)
cd /d "$srcTauri"
if errorlevel 1 exit /b 1
cargo build --release --locked --no-default-features --features embed-web-ui
if errorlevel 1 exit /b 1
if not exist "target\release\tabularis.exe" (
  echo Tabularis binary missing
  exit /b 1
)
copy /y "target\release\tabularis.exe" "$destExe"
exit /b %ERRORLEVEL%
"@
$utf8 = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText($cmdPath, $cmd, $utf8)
cmd.exe /d /c $cmdPath
exit $LASTEXITCODE
