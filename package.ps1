# Package a clean build of HEAD without replacing the editor's dist files.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root = $PSScriptRoot
$version = '0.1.0-beta.1'
$name = "nfs5_track_loader-v$version-win32"
Push-Location $root
try {
    $commit = git rev-parse --verify HEAD
    if ($LASTEXITCODE) { throw 'A Git checkout is required.' }
    $inputs = @('Cargo.toml','Cargo.lock','build.ps1','crates','examples','LICENSE')
    git diff --quiet HEAD -- $inputs
    if ($LASTEXITCODE) { throw 'Commit pending build input changes before packaging HEAD.' }
    $stage = Join-Path $root ('.local/references/pkg-' + [guid]::NewGuid().ToString('N').Substring(0,8))
    $payload = Join-Path $stage 'payload'
    $src = Join-Path $stage 'src'
    $licenses = Join-Path $payload 'licenses'
    New-Item -ItemType Directory -Path $src,$licenses -Force | Out-Null
    Write-Host "Staging in $stage"
    $sourceZip = Join-Path $payload 'source.zip'
    git archive --format=zip -o $sourceZip $commit -- $inputs README.md docs/package-contract.md docs/renderer-provenance.md docs/rendering-acceptance.md docs/release-notes.md openspec
    if ($LASTEXITCODE) { throw 'Source export failed.' }
    [IO.Compression.ZipFile]::ExtractToDirectory($sourceZip, $src)
    & "$src/build.ps1"
    if ($LASTEXITCODE) { throw 'Build failed.' }
    Copy-Item "$src/dist/nfs5_track_loader.asi","$src/dist/nfs5_track_loader.toml","$src/LICENSE" $payload
    Copy-Item "$root/docs/distribution/README.txt","$root/docs/distribution/CHANGELOG.md","$root/docs/distribution/THIRD-PARTY-NOTICES.md" $payload
    Copy-Item "$root/docs/distribution/mingw-w64-COPYING.txt","$src/crates/asi/native/LICENSE.renderer" $licenses
    Copy-Item "$src/crates/asi/native/LICENSE" "$licenses/LICENSE.queue"
    $rustRoot = rustc --print sysroot
    $rustDocs = Join-Path $rustRoot 'share/doc/rust'
    Copy-Item "$rustDocs/COPYRIGHT-library.html","$rustDocs/licenses/GCC-exception-3.1.txt","$rustDocs/licenses/MIT.txt","$rustDocs/licenses/Apache-2.0.txt" $licenses
    $gcc = Get-Command i686-w64-mingw32-g++.exe
    $mingw = Split-Path (Split-Path $gcc.Source)
    $headers = Join-Path $mingw 'i686-w64-mingw32/include'
    if (!(Select-String "$headers/_mingw_mac.h" -Pattern '^#define __MINGW64_VERSION_MAJOR\s+14$')) {
        throw 'Refresh the bundled MinGW-w64 14 notice for this toolchain.'
    }
    $pthread = (Get-Content "$headers/pthread.h" -Raw) -split '#ifndef WIN_PTHREADS_H'
    if ($pthread.Count -ne 2 -or $pthread[0] -notmatch 'Lockless') { throw 'Check winpthreads notices.' }
    $pthread[0] | Set-Content "$licenses/winpthreads.txt" -Encoding UTF8
    $metadata = cargo metadata --format-version 1 --manifest-path "$src/Cargo.toml" --locked --offline | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Dependency metadata failed.' }
    $dependencies = foreach ($pkg in $metadata.packages) {
        if (!$pkg.source) { continue }
        $id = "$($pkg.name)-$($pkg.version)"
        $dir = Split-Path $pkg.manifest_path
        if ($pkg.license -notmatch 'MIT') { throw "Review license for $id" }
        Copy-Item "$dir/LICENSE-MIT" "$licenses/$id-MIT.txt"
        if ($pkg.license -match 'Unicode') { Copy-Item "$dir/LICENSE-UNICODE" "$licenses/$id-Unicode.txt" }
        "$id  $($pkg.license)"
    }
    $dependencies | Set-Content "$licenses/dependencies.txt" -Encoding ascii
    @("NFS5 Track Loader v$version", "Source commit $commit", 'Target i686-pc-windows-gnu', (rustc -V), (cargo -V), "GCC $(i686-w64-mingw32-g++.exe -dumpfullversion)") |
        Set-Content "$payload/VERSION.txt" -Encoding ascii
    $files = Get-ChildItem $payload -Recurse -File | Sort-Object FullName
    $sums = foreach ($file in $files) {
        $path = $file.FullName.Substring($payload.Length+1).Replace('\','/')
        "$((Get-FileHash $file.FullName).Hash.ToLowerInvariant())  $path"
    }
    $sums | Set-Content "$payload/SHA256SUMS.txt" -Encoding ascii
    $zip = Join-Path $stage "$name.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($payload, $zip)
    $verify = Join-Path $stage 'verify'
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $verify)
    foreach ($line in Get-Content "$verify/SHA256SUMS.txt") {
        $hash,$path = $line -split '  ',2
        if ((Get-FileHash (Join-Path $verify $path)).Hash -ne $hash) { throw "Invalid checksum for $path" }
    }
    $out = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    Copy-Item $zip $out -Force
    "$((Get-FileHash $zip).Hash.ToLowerInvariant())  $name.zip" | Set-Content "$out/$name.zip.sha256" -Encoding ascii
    Write-Host "Verified $out/$name.zip"
}
finally {
    Pop-Location
}
