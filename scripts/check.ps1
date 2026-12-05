# The checks of the CI, in the same order (see CONTRIBUTING.md).
# Usage: powershell -ExecutionPolicy Bypass -File scripts\check.ps1 [-NoUpdate]
param([switch]$NoUpdate)

$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

function Invoke-Step([string]$Title, [scriptblock]$Command) {
    Write-Host "==> $Title"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Title" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

if (-not $NoUpdate) {
    Invoke-Step 'rustup update stable' { rustup update stable }
}
Invoke-Step 'cargo fmt --all --check' { cargo fmt --all --check }
Invoke-Step 'cargo clippy --workspace --all-targets -- -D warnings' { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Step 'cargo test --workspace' { cargo test --workspace }

Write-Host 'All checks passed.' -ForegroundColor Green
