<#
.SYNOPSIS
    Builds Trix.exe, the one program of 2.0, into target\app.

.DESCRIPTION
    Cargo cannot call it that yet. To Windows, `Trix.exe` and `trix.exe`, the
    command line tool, are the same name, and cargo puts both into one folder.
    So its name there is `trix-app.exe`, and this copies it to where it can have
    its own. Once the command line tool has been renamed (step 7 of the 2.0
    spec), this script can go.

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
        Copy-Item -LiteralPath (Join-Path $RepoRoot "target\$built\trix-app.exe") -Destination $target -Force
    }
    catch [System.IO.IOException] {
        throw "$target is in use. Quit Trix from its tray icon and run this again."
    }
    $file = Get-Item -LiteralPath $target
    # Cargo does not write the program again when only a test has changed. The gates
    # go by its time, and it is up to date as of now.
    $file.LastWriteTime = Get-Date
    Write-Host ("{0}  {1:N1} MB" -f $file.FullName, ($file.Length / 1MB))
}
finally {
    Pop-Location
}
