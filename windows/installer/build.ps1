#requires -Version 5
<#
  Builds the standard Windows installer (NSIS Modern UI 2) for OpenStudio.

  Prerequisites:
    - dist\OpenStudio.exe  (built from windows\studio: cargo build --release, then copied to dist\)
    - NSIS 3 (makensis.exe), e.g. `winget install NSIS.NSIS` or `choco install nsis`

  Usage (from anywhere):
    .\windows\installer\build.ps1 -Version 1.9.0
    -> writes dist\openstudio_installer.exe
#>
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [string]$AppExe = (Join-Path $PSScriptRoot "..\..\dist\OpenStudio.exe"),
  [string]$OutFile = (Join-Path $PSScriptRoot "..\..\dist\openstudio_installer.exe"),
  [string]$Makensis = ""
)
$ErrorActionPreference = "Stop"

function Find-Makensis {
  param([string]$Hint)
  if ($Hint) {
    if (Test-Path $Hint) { return (Resolve-Path $Hint).Path }
    throw "makensis.exe not found at '$Hint'"
  }
  $cands = @(
    (Join-Path ${env:ProgramFiles(x86)} "NSIS\makensis.exe"),
    (Join-Path $env:ProgramFiles "NSIS\makensis.exe"),
    (Join-Path $PSScriptRoot "tools\nsis\makensis.exe")
  )
  $cmd = Get-Command makensis.exe -ErrorAction SilentlyContinue
  if ($cmd) { $cands += $cmd.Source }
  foreach ($c in $cands) {
    if ($c -and (Test-Path $c)) { return (Resolve-Path $c).Path }
  }
  throw "makensis.exe not found. Install NSIS 3 (winget install NSIS.NSIS or choco install nsis) or pass -Makensis <path>."
}

$mk = Find-Makensis $Makensis
$app = (Resolve-Path -Path $AppExe -ErrorAction Stop).Path
# resolve relative paths against PowerShell's current location (not the process working directory)
$outFull = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutFile)
$outDir = Split-Path $outFull -Parent
if (!(Test-Path $outDir)) { New-Item -ItemType Directory -Force $outDir | Out-Null }

$parts = @($Version.Split('.'))
while ($parts.Count -lt 3) { $parts += '0' }
$vi = ($parts[0..2] -join '.') + '.0'

$script = Join-Path $PSScriptRoot "openstudio_installer.nsi"
$worker = (Resolve-Path (Join-Path $PSScriptRoot "..\sana_sprint_server.py")).Path
$license = (Resolve-Path (Join-Path $PSScriptRoot "..\..\LICENSE")).Path
$icon = (Resolve-Path (Join-Path $PSScriptRoot "..\studio\assets\app_icon.ico")).Path

$mkArgs = @(
  "/V2",
  "/DVERSION=$Version",
  "/DVI_VERSION=$vi",
  "/DAPP_EXE=$app",
  "/DWORKER_PY=$worker",
  "/DLICENSE_FILE=$license",
  "/DICON_FILE=$icon",
  "/DOUT_FILE=$outFull",
  $script
)
& $mk @mkArgs
if ($LASTEXITCODE -ne 0) { throw "makensis failed with exit code $LASTEXITCODE" }
Get-Item $outFull | Select-Object FullName, Length, LastWriteTime
