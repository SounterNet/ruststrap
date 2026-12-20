# Builds Ruststrap and puts it in dist\Ruststrap.exe
#
#   powershell -ExecutionPolicy Bypass -File build.ps1
#
# The GNU version of Rust lacks the assembler that its dlltool needs. Unless one
# is installed, this compiles the small replacement in tools\mini-dlltool first.

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Rust is not installed. Get it from https://rustup.rs'
}

# Windows does not run build scripts from paths longer than 260 characters
if (-not $env:CARGO_TARGET_DIR -and $root.Length -gt 90) {
    $env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'ruststrap-build'
}
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }

# otherwise the .exe has the paths of the libraries in it, with your user name
$flags = @("--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$target=target")

$rustHost = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
if ($rustHost -eq 'x86_64-pc-windows-gnu' -and -not (Get-Command as.exe -ErrorAction SilentlyContinue)) {
    New-Item -ItemType Directory -Force $target | Out-Null
    $dlltool = Join-Path $target 'mini-dlltool.exe'
    rustc -O (Join-Path $root 'tools\mini-dlltool\main.rs') -o $dlltool
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile mini-dlltool' }
    $flags += "-Cdlltool=$dlltool"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f

cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'The build has failed' }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item (Join-Path $target 'release\ruststrap.exe') (Join-Path $dist 'Ruststrap.exe') -Force
Write-Host "Done: $(Join-Path $dist 'Ruststrap.exe')"
