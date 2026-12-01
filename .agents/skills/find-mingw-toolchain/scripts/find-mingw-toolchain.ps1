# Read-only, bounded discovery for Windows i686 MinGW-w64 toolchains.
[CmdletBinding()]
param(
    [string]$BinPath,
    [string[]]$SearchRoot = @(),
    [ValidateRange(0, 6)][int]$MaxDepth = 3,
    [switch]$SearchOnly,
    [switch]$Verify
)

$ErrorActionPreference = 'Stop'
$candidates = @{}
$diagnostics = [System.Collections.Generic.List[string]]::new()
$required = @('i686-w64-mingw32-gcc.exe', 'dlltool.exe', 'dllwrap.exe')

function Test-BinDir([string]$Dir) {
    foreach ($name in $required) {
        if (-not (Test-Path -LiteralPath (Join-Path $Dir $name) -PathType Leaf)) {
            return $false
        }
    }
    return $true
}

function Add-Candidate([string]$Path, [string]$Source) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return }
    try {
        $expanded = [Environment]::ExpandEnvironmentVariables($Path.Trim().Trim('"'))
        $item = Get-Item -LiteralPath $expanded -Force -ErrorAction Stop
        $directory = if ($item.PSIsContainer) { $item.FullName } else { $item.Directory.FullName }
        $target = $null
        foreach ($probe in @($directory, (Join-Path $directory 'bin'))) {
            if (Test-BinDir $probe) {
                $target = (Get-Item -LiteralPath $probe -Force).FullName
                break
            }
        }
        if (-not $target) { return }
        if (-not $candidates.ContainsKey($target)) {
            $candidates[$target] = [pscustomobject]@{
                bin_dir = $target
                gcc = Join-Path $target 'i686-w64-mingw32-gcc.exe'
                dlltool = Join-Path $target 'dlltool.exe'
                dllwrap = Join-Path $target 'dllwrap.exe'
                sources = [System.Collections.Generic.List[string]]::new()
            }
        }
        if (-not $candidates[$target].sources.Contains($Source)) {
            $candidates[$target].sources.Add($Source)
        }
    } catch {
        $diagnostics.Add("${Source}: $($_.Exception.Message)")
    }
}

function Get-GccTarget([string]$Gcc) {
    try {
        $start = [System.Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $Gcc
        $start.Arguments = '-dumpmachine'
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.CreateNoWindow = $true
        $process = [System.Diagnostics.Process]::Start($start)
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(10000)) {
            try { $process.Kill() } catch { }
            return $null
        }
        $text = $stdout.Result.Trim()
        $errors = $stderr.Result.Trim()
        if ($process.ExitCode -ne 0) {
            if ($errors) { $diagnostics.Add("$Gcc -dumpmachine: $errors") }
            return $null
        }
        return $text
    } catch {
        $diagnostics.Add("$Gcc -dumpmachine: $($_.Exception.Message)")
        return $null
    }
}

if ($BinPath) {
    Add-Candidate $BinPath 'explicit path'
    if ($candidates.Count -eq 0) {
        $diagnostics.Add('Explicit path is not a validated i686 toolchain; no fallback performed.')
    }
} else {
    $roots = [System.Collections.Generic.List[string]]::new()
    foreach ($path in $SearchRoot) { $roots.Add($path) }
    if (-not $SearchOnly) {
        $hint = $env:MODHOOK_MINGW_BIN
        if ($hint) {
            Add-Candidate $hint 'environment MODHOOK_MINGW_BIN'
            $matched = @($candidates.Values | Where-Object {
                $_.sources.Contains('environment MODHOOK_MINGW_BIN')
            })
            if ($matched.Count -eq 0) {
                $diagnostics.Add('MODHOOK_MINGW_BIN: no validated toolchain at the configured path')
            }
        }
        foreach ($command in @(Get-Command 'i686-w64-mingw32-gcc.exe' -CommandType Application -All -ErrorAction SilentlyContinue)) {
            Add-Candidate $command.Source 'PATH'
        }
        foreach ($path in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
            if ($path) { $roots.Add($path) }
        }
        if ($env:LOCALAPPDATA) { $roots.Add((Join-Path $env:LOCALAPPDATA 'Programs')) }
        if ($env:USERPROFILE) {
            foreach ($relative in @('tools', 'Downloads', 'Desktop', 'scoop\apps')) {
                $roots.Add((Join-Path $env:USERPROFILE $relative))
            }
        }
        if ($env:ChocolateyInstall) { $roots.Add((Join-Path $env:ChocolateyInstall 'lib')) }
        # Inspect common containers on fixed disks, not whole disk trees.
        foreach ($drive in [System.IO.DriveInfo]::GetDrives()) {
            if ($drive.DriveType -ne 'Fixed' -or -not $drive.IsReady) { continue }
            $root = $drive.RootDirectory.FullName
            foreach ($container in @('Tools', 'Apps', 'Software', 'Programs', 'mingw32', 'mingw64', 'msys64', 'msys2')) {
                $roots.Add((Join-Path $root $container))
            }
            foreach ($directory in @(Get-ChildItem -LiteralPath $root -Directory -Filter '*mingw*' -ErrorAction SilentlyContinue)) {
                $roots.Add($directory.FullName)
            }
        }
    }
    foreach ($path in @($roots | Select-Object -Unique)) {
        if (-not (Test-Path -LiteralPath $path -PathType Container)) { continue }
        $queue = [System.Collections.Generic.Queue[object]]::new()
        $queue.Enqueue(@{ path = $path; depth = 0 })
        $count = 0
        while ($queue.Count) {
            $entry = $queue.Dequeue()
            $directory = Get-Item -LiteralPath $entry.path -Force -ErrorAction SilentlyContinue
            if (-not $directory -or ($directory.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
                continue
            }
            if (++$count -gt 3000) {
                $diagnostics.Add("${path}: directory limit reached")
                break
            }
            Add-Candidate $directory.FullName "search $path"
            if ($entry.depth -ge $MaxDepth) { continue }
            $scanErrors = @()
            Get-ChildItem -LiteralPath $directory.FullName -Directory -Force -ErrorAction SilentlyContinue -ErrorVariable scanErrors |
                ForEach-Object { $queue.Enqueue(@{ path = $_.FullName; depth = $entry.depth + 1 }) }
            if ($scanErrors.Count) {
                $diagnostics.Add("$($directory.FullName): some directories unavailable")
            }
        }
    }
}

if ($Verify -and $candidates.Count) {
    foreach ($candidate in @($candidates.Values)) {
        $target = Get-GccTarget $candidate.gcc
        if ($target -ne 'i686-w64-mingw32') {
            if ($target) {
                $diagnostics.Add("$($candidate.bin_dir): gcc target is '$target', expected i686-w64-mingw32")
            } else {
                $diagnostics.Add("$($candidate.bin_dir): could not execute the selected gcc")
            }
            $candidates.Remove($candidate.bin_dir)
        }
    }
}

$items = @($candidates.Values | Sort-Object bin_dir)
$status = if ($items.Count -eq 1) { 'found' } elseif ($items.Count -gt 1) { 'ambiguous' } else { 'not_found' }
[pscustomobject]@{
    status = $status
    candidates = $items
    diagnostics = @($diagnostics.ToArray())
} | ConvertTo-Json -Depth 5
