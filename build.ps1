$ErrorActionPreference = 'Stop'
$env:RUSTUP_HOME = Join-Path $PSScriptRoot '.tools/rustup'
$env:CARGO_HOME = Join-Path $PSScriptRoot '.tools/cargo'
$cargo = Join-Path $env:CARGO_HOME 'bin/cargo.exe'
if (-not (Test-Path -LiteralPath $cargo)) {
    throw 'Install the local Rust toolchain in .tools before building.'
}
$mingw = Get-ChildItem (Join-Path $PSScriptRoot '.tools/llvm-mingw-*-ucrt-x86_64') -Directory | Select-Object -First 1
if (-not $mingw) {
    throw 'Unpack the x86_64 LLVM-MinGW UCRT toolchain in .tools before building.'
}
$mingwBin = Join-Path $mingw.FullName 'bin'
$env:PATH = "$(Join-Path $env:CARGO_HOME 'bin');$mingwBin;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = 'rust-lld'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = '-C link-self-contained=yes'
& $cargo build --release --locked --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
exit $LASTEXITCODE
