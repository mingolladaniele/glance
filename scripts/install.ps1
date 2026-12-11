# Builds the installer and installs Glance silently for the current user. The installer closes the running instance and starts the new one.
$ErrorActionPreference = "Stop"
$setup = & (Join-Path $PSScriptRoot "build-installer.ps1") | Select-Object -Last 1
$p = Start-Process -FilePath $setup -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -PassThru
$p.WaitForExit()
if ($p.ExitCode -ne 0) { throw "installer exited with $($p.ExitCode)" }
Write-Output "Installed Glance from $setup"
