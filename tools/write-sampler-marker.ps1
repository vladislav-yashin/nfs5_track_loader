# Explicit opt-in for a finished, staged CRP. Never replace an existing marker.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Geometry)

$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Geometry
if ($file -isnot [System.IO.FileInfo] -or $file.Extension -ne '.crp' -or
    ($file.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
    throw 'Expected a regular staged geometry file with a .crp extension.'
}
$path = $file.FullName + '.samplers'
$source = $file.OpenRead()
try {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $hash = [System.BitConverter]::ToString($sha.ComputeHash($source)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
    $bytes = [System.Text.Encoding]::ASCII.GetBytes("NFS5-CRP-SAMPLERS-1 $hash`n")
    $output = [System.IO.File]::Open($path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write)
    try {
        $output.Write($bytes, 0, $bytes.Length)
    } finally {
        $output.Dispose()
    }
} finally {
    $source.Dispose()
}
Write-Output $path
