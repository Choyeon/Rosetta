# Build a self-contained Rosetta executable, including the browser editor.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    & "$PSScriptRoot/build-browser.ps1"
    cargo build --release --locked -p rosetta
    if ($LASTEXITCODE -ne 0) { throw 'Failed to build the Rosetta executable' }
} finally {
    Pop-Location
}
