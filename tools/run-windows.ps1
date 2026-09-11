# Build the Rust core and launch the Windows app.
#
# Run from an ordinary PowerShell prompt (NOT Git Bash: Git Bash ships a
# coreutils link.exe that shadows the MSVC linker and produces a baffling
# "link: extra operand" error — see README "Known toolchain notes").
#
#   .\tools\run-windows.ps1            # debug run
#   .\tools\run-windows.ps1 -Release   # release build

param([switch]$Release)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

Write-Host "==> Building the Rust core (release)" -ForegroundColor Cyan
cargo build --release -p ffi
if ($LASTEXITCODE -ne 0) { throw "core build failed" }

$dll = Join-Path $repo 'target\release\onedoc_core.dll'
if (-not (Test-Path $dll)) { throw "expected $dll" }
Write-Host "    $dll  ($((Get-Item $dll).Length) bytes)" -ForegroundColor DarkGray

Set-Location (Join-Path $repo 'apps\client')
if ($Release) {
  Write-Host "==> flutter build windows --release" -ForegroundColor Cyan
  flutter build windows --release
} else {
  Write-Host "==> flutter run -d windows" -ForegroundColor Cyan
  flutter run -d windows
}
