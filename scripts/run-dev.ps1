# Runs the build in target\release next to the installed Glance, with its own profile in %APPDATA%\Glance-dev
# (own config, Google token, cache and log, a second tray icon called "Glance dev", no autostart changes).
$ErrorActionPreference = "Stop"
$exe = Join-Path $PSScriptRoot "..\target\release\glance.exe" | Resolve-Path
$dir = Join-Path $env:APPDATA "Glance-dev"
New-Item -ItemType Directory -Force $dir | Out-Null
$cfg = Join-Path $dir "config.toml"
$main = Join-Path $env:APPDATA "Glance\config.toml"
if (-not (Test-Path $cfg) -and (Test-Path $main)) {
    Copy-Item $main $cfg
    Write-Output "Copied config.toml from the installed Glance"
}
$env:GLANCE_DIR = $dir
Start-Process -FilePath $exe
Write-Output "Started $exe with profile $dir"
