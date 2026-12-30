# Build the browser module before compiling the server that embeds it.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $version = wasm-bindgen --version
    if ($LASTEXITCODE -ne 0 -or $version -ne 'wasm-bindgen 0.2.131') {
        throw 'Install wasm-bindgen-cli 0.2.131 with cargo install wasm-bindgen-cli --version 0.2.131 --locked'
    }
    $target = 'wasm32-unknown-unknown'
    $artifacts = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    # Keep target_features available until wasm-bindgen has inspected the module.
    cargo build --locked -p rosetta-browser --target $target --profile browser
    if ($LASTEXITCODE -ne 0) { throw 'Failed to build the Rosetta editor' }
    wasm-bindgen --target web --remove-name-section --no-typescript --out-name editor --out-dir crates/web/assets/pkg (Join-Path $artifacts "$target/browser/rosetta_browser.wasm")
    if ($LASTEXITCODE -ne 0) { throw 'Failed to generate browser bindings' }
} finally {
    Pop-Location
}
