# Build Folio.exe (release). One command, from the repo root:
#   .\build.ps1
# Needs Rust (the pinned toolchain in rust-toolchain.toml installs itself
# through rustup) with the MSVC target. The exe lands in
# target\x86_64-pc-windows-msvc\release\Folio.exe
$ErrorActionPreference = "Stop"
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$exe = "target\x86_64-pc-windows-msvc\release\Folio.exe"
$item = Get-Item $exe
$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
Write-Host "Folio.exe  $($item.Length) bytes  SHA-256 $hash"
