# Isolated behavioral checks; never execute a real or fixture compiler.
$ErrorActionPreference = 'Stop'
$finder = Join-Path $PSScriptRoot 'find-mingw-toolchain.ps1'
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('mingw-discovery-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $testRoot | Out-Null

function Assert-Result($Result, [string]$Status, [int]$Count) {
    if ($Result.status -ne $Status -or @($Result.candidates).Count -ne $Count) {
        throw "Expected $Status with $Count candidates; got $($Result | ConvertTo-Json -Depth 5)"
    }
}

function New-Fixture([string]$Name) {
    $bin = Join-Path $testRoot $Name
    New-Item -ItemType Directory -Path $bin -Force | Out-Null
    foreach ($file in @('i686-w64-mingw32-gcc.exe', 'dlltool.exe', 'dllwrap.exe')) {
        [IO.File]::WriteAllBytes((Join-Path $bin $file), [byte[]]@())
    }
    return $bin
}

try {
    Assert-Result ((& $finder -SearchOnly -SearchRoot $testRoot) | ConvertFrom-Json) 'not_found' 0

    $first = New-Fixture 'toolchain one\mingw32\bin'
    $result = (& $finder -SearchOnly -SearchRoot $testRoot) | ConvertFrom-Json
    Assert-Result $result 'found' 1
    if ($result.candidates[0].bin_dir -ne $first) { throw 'Unexpected bin_dir' }

    foreach ($path in @($first, (Join-Path $first 'i686-w64-mingw32-gcc.exe'), (Split-Path -Parent $first))) {
        Assert-Result ((& $finder -BinPath $path) | ConvertFrom-Json) 'found' 1
    }

    Assert-Result ((& $finder -SearchOnly -SearchRoot $testRoot -MaxDepth 1) | ConvertFrom-Json) 'not_found' 0
    Assert-Result ((& $finder -SearchOnly -SearchRoot @($testRoot, $testRoot, $first)) | ConvertFrom-Json) 'found' 1

    $second = New-Fixture 'toolchain two\mingw32\bin'
    Assert-Result ((& $finder -SearchOnly -SearchRoot @($testRoot, $first)) | ConvertFrom-Json) 'ambiguous' 2

    Remove-Item -LiteralPath (Join-Path $second 'dllwrap.exe')
    Assert-Result ((& $finder -SearchOnly -SearchRoot $testRoot) | ConvertFrom-Json) 'found' 1
    Assert-Result ((& $finder -BinPath (Join-Path $testRoot 'missing') -SearchRoot $testRoot) | ConvertFrom-Json) 'not_found' 0

    # Verify rejects a present but non-executable gcc; it never executes fixtures
    # as a positive path because the test uses empty files.
    Assert-Result ((& $finder -SearchOnly -SearchRoot $testRoot -Verify) | ConvertFrom-Json) 'not_found' 0

    $previous = $env:MODHOOK_MINGW_BIN
    try {
        $env:MODHOOK_MINGW_BIN = $first
        $empty = Join-Path $testRoot 'empty'
        New-Item -ItemType Directory -Path $empty | Out-Null
        Assert-Result ((& $finder -SearchOnly -SearchRoot $empty) | ConvertFrom-Json) 'not_found' 0
        $result = (& $finder) | ConvertFrom-Json
        $matched = @($result.candidates | Where-Object { $_.bin_dir -eq $first })
        if ($matched.Count -ne 1) { throw 'The MODHOOK_MINGW_BIN hint was not discovered' }
    } finally {
        $env:MODHOOK_MINGW_BIN = $previous
    }

    Write-Output 'All MinGW discovery checks passed.'
} finally {
    # Verify the absolute cleanup target stays beneath the temporary directory.
    $resolved = [IO.Path]::GetFullPath($testRoot)
    $tempPrefix = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if (-not $resolved.StartsWith($tempPrefix, [StringComparison]::OrdinalIgnoreCase) -or
        (Split-Path -Leaf $resolved) -notlike 'mingw-discovery-*') {
        throw 'Refusing cleanup outside the test temporary directory'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
