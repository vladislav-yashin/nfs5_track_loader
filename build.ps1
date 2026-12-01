# Validate, build and smoke-test the custom-track loader.
# Does not install anything and does not launch the game.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
Push-Location $root
try {
    if (-not (Get-Command i686-w64-mingw32-gcc.exe -ErrorAction SilentlyContinue)) {
        throw 'Add the 32-bit MinGW-w64 bin directory to PATH before building.'
    }

    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { throw 'Formatting check failed.' }

    & cargo clippy --workspace --all-targets --locked -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'Clippy failed.' }

    & cargo test --workspace --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }

    & cargo build --release --workspace --locked --target i686-pc-windows-gnu
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

    $release = Join-Path $root 'target\i686-pc-windows-gnu\release'
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $asi = Join-Path $dist 'nfs5_custom_tracks.asi'
    Copy-Item (Join-Path $release 'nfs5_custom_tracks.dll') $asi -Force

    $dump = & objdump.exe -f -p $asi
    if ($LASTEXITCODE -ne 0) {
        throw 'objdump could not read the loader image.'
    }
    if (-not ($dump -match 'pei-i386')) {
        throw 'The loader is not a 32-bit PE image.'
    }
    if (-not ($dump -match '\bInitializeASI\b')) {
        throw 'The loader does not export InitializeASI.'
    }

    # Passive smoke test: load the ASI in a 32-bit process, call the export and
    # check that discovery wrote its log. The game is never started.
    $sandbox = Join-Path $env:TEMP "nfs5-asi-smoke-$PID"
    if (Test-Path $sandbox) { Remove-Item -Recurse -Force $sandbox }
    New-Item -ItemType Directory -Force -Path $sandbox | Out-Null
    Copy-Item (Join-Path $root 'examples\CustomTracks') $sandbox -Recurse

    $smoke = & (Join-Path $release 'nfs5-asi-smoke.exe') $asi $sandbox
    if ($LASTEXITCODE -ne 0) { throw 'The passive ASI smoke test failed.' }

    $log = Get-Content (Join-Path $sandbox 'nfs5_custom_tracks.log') -Raw
    foreach ($expected in @('package ok: brands_hatch_indy', 'CreateFileA=true', 'track-scan=true')) {
        if ($log -notmatch [regex]::Escape($expected)) {
            throw "The loader log does not contain '$expected'."
        }
    }
    $smokeText = @($smoke) -join "`n"
    foreach ($expected in @('package resource served through the file layer', 'track scan lists')) {
        if ($smokeText -notmatch [regex]::Escape($expected)) {
            throw "The smoke output does not contain '$expected'."
        }
    }
    Remove-Item -Recurse -Force $sandbox

    Write-Host "loader: $asi"
}
finally {
    Pop-Location
}
