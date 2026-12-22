<#
.SYNOPSIS
    Builds Trix.exe, all there is of Trix, into target\app.

.DESCRIPTION
    Into a folder of its own, for two reasons. While the Trix in there is running, cargo
    can still build a new one; only putting it in place has to wait. And the gates go by
    how old it is: cargo does not write the program again when only a test has changed,
    so this says that it is up to date as of now.

.PARAMETER Dev
    The quick build for trying something out, into target\app-dev. It is slower
    and bigger and opens a console of its own, so nothing is measured with it.
#>
[CmdletBinding()]
param([switch]$Dev)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
# Typed, because PowerShell makes a plain string of a list with one entry, and then
# hands cargo its letters one by one.
[string[]]$options = if ($Dev) { @() } else { @('--release') }
$built, $folder = if ($Dev) { 'debug', 'app-dev' } else { 'release', 'app' }

Push-Location $RepoRoot
try {
    & cargo build @options --locked -p trix-app
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }

    $target = Join-Path $RepoRoot "target\$folder\Trix.exe"
    New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
    try {
        Copy-Item -LiteralPath (Join-Path $RepoRoot "target\$built\Trix.exe") -Destination $target -Force
    }
    catch [System.IO.IOException] {
        throw "$target is in use. Quit Trix from its tray icon and run this again."
    }
    $file = Get-Item -LiteralPath $target
    $file.LastWriteTime = Get-Date
    # Trix clears away what 1.x has left on a computer, but not if it stands where cargo
    # builds, which it knows by this file. The Trix that is used here may still be a 1.x.
    $null = New-Item -ItemType File -Force (Join-Path (Split-Path -Parent $target) '.cargo-lock')
    Write-Host ("{0}  {1:N1} MB" -f $file.FullName, ($file.Length / 1MB))
}
finally {
    Pop-Location
}
