# Validate, build and smoke-test the custom-track loader.
# Does not install anything and does not launch the game.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
Push-Location $root
try {
    if (-not (Get-Command i686-w64-mingw32-gcc.exe -ErrorAction SilentlyContinue) -or
        -not (Get-Command 'i686-w64-mingw32-g++.exe' -ErrorAction SilentlyContinue)) {
        throw 'Add 32-bit MinGW-w64 with GCC and G++ to PATH before building.'
    }

    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { throw 'Formatting check failed.' }

    & cargo clippy --workspace --all-targets --locked -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'Clippy failed.' }

    & cargo clippy --workspace --all-targets --locked --target i686-pc-windows-gnu -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw '32-bit Clippy failed.' }

    & cargo test --workspace --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }

    $parserTest = Join-Path $root 'target\package-scene-test.exe'
    & i686-w64-mingw32-g++.exe -std=c++20 -O2 -static -mstackrealign -msse2 -mfpmath=sse -DNOMINMAX `
        -Icrates/asi/native crates/asi/tests/package-scene.cpp crates/asi/native/package-scene.cpp -o $parserTest
    if ($LASTEXITCODE -ne 0) { throw 'Could not build native package tests.' }
    & $parserTest
    if ($LASTEXITCODE -ne 0) { throw 'Native package tests failed.' }

    $queueTest = Join-Path $root 'target\native-queue-test.exe'
    & i686-w64-mingw32-g++.exe -std=c++20 -O2 -static -mstackrealign -msse2 -mfpmath=sse -DNOMINMAX `
        -Icrates/asi/native crates/asi/tests/native-queue.cpp crates/asi/native/native-queue.s -o $queueTest
    if ($LASTEXITCODE -ne 0) { throw 'Could not build native queue tests.' }
    & $queueTest
    if ($LASTEXITCODE -ne 0) { throw 'Native queue tests failed.' }

    & cargo build --release --workspace --locked --target i686-pc-windows-gnu
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

    $release = Join-Path $root 'target\i686-pc-windows-gnu\release'
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $asi = Join-Path $dist 'nfs5_track_loader.asi'
    Copy-Item (Join-Path $release 'nfs5_track_loader.dll') $asi -Force
    $config = Join-Path $dist 'nfs5_track_loader.toml'
    Copy-Item (Join-Path $root 'examples\nfs5_track_loader.toml') $config -Force
    Remove-Item (Join-Path $dist 'nfs5_track_loader.ini') -Force -ErrorAction SilentlyContinue

    $dump = & objdump.exe -f -p $asi
    if ($LASTEXITCODE -ne 0) {
        throw 'objdump could not read the loader image.'
    }
    if (-not ($dump -match 'pei-i386')) {
        throw 'The loader is not a 32-bit PE image.'
    }
    if (@($dump -match '\bInitializeASI\b').Count -ne 1) {
        throw 'Expected one InitializeASI export.'
    }
    if ($dump -match 'DLL Name:\s+(libstdc\+\+|libgcc|libwinpthread|nfs5[-_])') {
        throw 'The ASI requires a separate compiler runtime or renderer.'
    }

    # Passive smoke test: load the ASI in a 32-bit process, call the export and
    # check that discovery wrote its log. The game is never started.
    $sandbox = Join-Path $env:TEMP "nfs5-asi-smoke-$PID"
    if (Test-Path $sandbox) { Remove-Item -Recurse -Force $sandbox }
    New-Item -ItemType Directory -Force -Path $sandbox | Out-Null
    Copy-Item (Join-Path $root 'examples\CustomTracks') $sandbox -Recurse
    Copy-Item $config (Join-Path $sandbox 'nfs5_track_loader.toml') -Force

    $alphaTest = Join-Path $root 'target\layered-alpha-test.exe'
    & i686-w64-mingw32-g++.exe -std=c++20 -O2 -static -mstackrealign -msse2 -mfpmath=sse -DNOMINMAX `
        -municode -Icrates/asi/native crates/asi/tests/layered-alpha.cpp crates/asi/native/d3d11-package.cpp `
        crates/asi/native/frame-diagnostics.cpp -o $alphaTest -ld3d11 -ldxgi -ld3dcompiler -luser32
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the layered transparency test.' }
    & $alphaTest (Join-Path $sandbox 'layers.fsh')
    if ($LASTEXITCODE -ne 0) { throw 'D3D11 WARP layered transparency test failed.' }

    $smoke = & (Join-Path $release 'nfs5-asi-smoke.exe') $asi $sandbox
    if ($LASTEXITCODE -ne 0) { throw 'The passive ASI smoke test failed.' }

    $log = Get-Content (Join-Path $sandbox 'nfs5_track_loader.log') -Raw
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
    # A new process reloads the TOML and repeats the same file-open checks with tracing.
    Set-Content -LiteralPath (Join-Path $sandbox 'nfs5_track_loader.toml') -Value @('[loader]', 'log_level = 0') -Encoding ascii
    $traceSmoke = & (Join-Path $release 'nfs5-asi-smoke.exe') $asi $sandbox
    if ($LASTEXITCODE -ne 0) { throw 'The traced ASI smoke test failed.' }
    $traceLog = Get-Content (Join-Path $sandbox 'nfs5_track_loader.log') -Raw
    if ($traceLog -notmatch '\[TRACE\].*package.*brands_hatch_indy\.crp') {
        throw 'The traced smoke test did not exercise package logging.'
    }
    Remove-Item -Recurse -Force $sandbox

    Write-Host "loader: $asi"
}
finally {
    Pop-Location
}
