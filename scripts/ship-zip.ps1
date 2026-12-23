<#
.SYNOPSIS
    Builds the files that get attached to a GitHub release, and refuses to build ones
    that cannot be trusted.

.DESCRIPTION
    A release has three files:

      Trix-<version>-Windows.zip      Trix.exe and README.txt, in a folder named Trix.
                                      What people download, and what 2.x updates itself
                                      with.
      trix-v<version>-win-x64.zip     The same program three times, as trix.exe,
                                      trix-daemon.exe and trix-ui.exe. The updater in
                                      every Trix 1.x knows this name and those three
                                      programs, and cannot be taught anything else. It
                                      is there for that one alone, and goes once nobody
                                      uses 1.x any more: see -WithoutTrix1.
      SHA256SUMS.txt                  One line for each. Both updaters refuse what they
                                      cannot check, and then say nothing about it.

    There is no installer, so these zips ARE the product: whatever they contain is what
    a stranger downloads and runs. And a release is the one build nobody looks at again,
    so a mistake in it is discovered by users. That is why most of this is checks:

      * The working tree is clean. A zip built from uncommitted edits cannot be made
        again from the tag it ships under. -AllowDirty overrides this for a trial, and
        the names of the zips say so then.

      * docs\ship\README.txt names the version being built. It carries the "what's new"
        section, and one that still describes the release before misinforms.

      * THIRD-PARTY-NOTICES.txt names every library in the program. Their licences ask
        for that, and this script puts it at the end of the README.

      * All tests pass. The test command is not piped anywhere, and must not be: the
        exit code of `cmd | tail` is tail's. While the zip of 0.4.0 was built by hand
        that turned this check into decoration.

      * The program reports the expected version when it is run from the STAGED folder,
        and its version resource agrees. Staged and not target\release, so that what is
        checked is the file that ships. No timestamp is compared: this script runs cargo
        itself, and cargo knows better than a clock what is up to date.

      * Both zips hold what the updater that reads them asks for, and are not larger
        than it accepts.

    It never starts the recorder, which would use the settings and the clips of whoever
    runs this. Asking for the version does not start anything. And it never commits, tags
    or pushes: publishing the release by hand is what makes the tag.

    THE RUN COMES APART IN THE MIDDLE, for signing in CI: -StageOnly stops once the
    program is staged, -FromStage picks it up and packs it. There is one file to sign,
    because the second zip is made of it as well. The staged program is checked in both
    halves, because signing rewrites it.

      scripts\ship-zip.ps1 -StageOnly -StageDir C:\work
      (sign C:\work\Trix\Trix.exe)
      scripts\ship-zip.ps1 -FromStage -StageDir C:\work -OutDir C:\out

    The first half writes release.json beside the staged folder, so that the second one
    does not have to be told again what it is packing.

.PARAMETER OutDir
    Where the files are written. By default the folder above the repo: a zip inside it is
    one `git add .` away from being committed.

.PARAMETER StageDir
    The work folder. By default a temporary one, which is deleted again. One that is
    named here is left alone. Required with -FromStage.

.PARAMETER StageOnly
    Builds and stages, then stops.

.PARAMETER FromStage
    Checks and packs what is in -StageDir.

.PARAMETER WithoutTrix1
    Leaves out the zip for the updater of 1.x. Whoever still has 1.x is not told of new
    versions from then on. `scripts\old-updates.ps1` says how many still use it.

.PARAMETER SkipTests
    For working on the packing itself. The names of the zips say so then.

.PARAMETER AllowDirty
    Permits a build from a dirty working tree. The names of the zips say so then.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\ship-zip.ps1
#>
[CmdletBinding()]
param(
    [string]$OutDir,
    [string]$StageDir,
    [switch]$StageOnly,
    [switch]$FromStage,
    [switch]$WithoutTrix1,
    [switch]$SkipTests,
    [switch]$AllowDirty
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Split-Path -Parent $RepoRoot }

if ($StageOnly -and $FromStage) {
    throw '-StageOnly and -FromStage are the two halves of one run. Pass one of them, or neither.'
}
if ($FromStage -and -not $StageDir) {
    throw '-FromStage needs -StageDir: the folder the first half was told to leave behind.'
}

# `MAX_BYTES` in the updaters of 1.x and 2.x. They refuse anything larger.
$MaxBytes = 64MB

$script:Passed = 0
# There is no point in packing what did not build, so the first failure is the end.
function Require {
    param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][bool]$Condition, [string]$Detail = '')
    if (-not $Condition) {
        Write-Host "  [FAIL] $Name -- $Detail" -ForegroundColor Red
        throw "$Name -- $Detail"
    }
    Write-Host "  [PASS] $Name" -ForegroundColor Green
    $script:Passed++
}

# Text files that are read by updaters, and by people in Notepad: UTF-8 without a mark.
function Write-Text {
    param([string]$Path, [string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

# It is a windowed program, so its answer has to be fetched through a pipe. That is how
# the updaters ask as well.
function Get-ProgramVersion {
    param([string]$Program)
    $asked = New-Object System.Diagnostics.ProcessStartInfo $Program, '--version'
    $asked.UseShellExecute = $false; $asked.RedirectStandardOutput = $true
    $process = [System.Diagnostics.Process]::Start($asked)
    $answer = $process.StandardOutput.ReadToEnd().Trim()
    $process.WaitForExit()
    $answer
}

function Test-Program {
    param([string]$Program, [string]$Version)
    $answer = Get-ProgramVersion $Program
    Require 'Trix.exe says which version it is' ($answer -eq "trix $Version") "'$answer', expected 'trix $Version'"
    # `trix-app\src\leftovers.rs` goes by the name in there, and Explorer shows the rest.
    $info = (Get-Item -LiteralPath $Program).VersionInfo
    Require 'and so does what Windows shows of it' `
        ($info.FileVersion -eq $Version -and $info.OriginalFilename -eq 'Trix.exe' -and $info.FileDescription -eq 'Trix') `
        "'$($info.FileVersion)', '$($info.OriginalFilename)', '$($info.FileDescription)'"
}

# Packs a folder and everything in it. The zip format wants forward slashes, and what is
# packed with backslashes only Windows unpacks. PowerShell 5.1 writes those, with
# Compress-Archive and with this one alike, unless it is told otherwise before the first
# use.
[AppContext]::SetSwitch('Switch.System.IO.Compression.ZipFile.UseBackslash', $false)
Add-Type -AssemblyName System.IO.Compression.FileSystem
function New-Zip {
    param([string]$Folder, [string]$Name)
    $path = Join-Path $OutDir $Name
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
    # In a folder of their own, so that unzipping into Downloads does not strew them there.
    [System.IO.Compression.ZipFile]::CreateFromDirectory($Folder, $path, [System.IO.Compression.CompressionLevel]::Optimal, $true)
    $path
}

# Whether an updater finds in there what it asks for, and nothing is in there besides.
function Test-Zip {
    param([string]$Zip, [string]$Folder, [string[]]$Files)
    $archive = [System.IO.Compression.ZipFile]::OpenRead($Zip)
    try { $found = @($archive.Entries | ForEach-Object { $_.FullName } | Sort-Object) } finally { $archive.Dispose() }
    $wanted = @($Files | ForEach-Object { "$Folder/$_" } | Sort-Object)
    $size = (Get-Item -LiteralPath $Zip).Length
    Require "$(Split-Path -Leaf $Zip) holds what its updater asks for" (($found -join '|') -eq ($wanted -join '|')) `
        "it holds $($found -join ', ')"
    Require ('and is not too large for it  [{0:N1} MB]' -f ($size / 1MB)) ($size -le $MaxBytes) "$size bytes, at most $MaxBytes"
}

# The second half: from a staged program to the files of a release.
function Complete-Package {
    param([string]$Work, $Release)
    Write-Host ''
    Write-Host 'Check the staged program and pack it' -ForegroundColor Cyan

    $version = $Release.version
    $stage = Join-Path $Work 'Trix'
    $program = Join-Path $stage 'Trix.exe'
    Test-Program $program $version

    $null = New-Item -ItemType Directory -Force $OutDir
    $zips = @(New-Zip $stage "Trix-$version-Windows$($Release.suffix).zip")
    Test-Zip $zips[0] 'Trix' 'Trix.exe', 'README.txt'

    if (-not $WithoutTrix1) {
        $name = "trix-v$version-win-x64$($Release.suffix)"
        $old = Join-Path $Work $name
        if (Test-Path -LiteralPath $old) { Remove-Item -Recurse -Force -LiteralPath $old }
        $null = New-Item -ItemType Directory $old
        # Copies, and not small programs that start the real one: there is one file for
        # virus scanners to know.
        $programs = 'trix.exe', 'trix-daemon.exe', 'trix-ui.exe'
        foreach ($copy in $programs) { Copy-Item -LiteralPath $program (Join-Path $old $copy) }
        Copy-Item -LiteralPath (Join-Path $stage 'README.txt') $old
        $answer = Get-ProgramVersion (Join-Path $old 'trix.exe')
        Require 'trix.exe answers the updater of 1.x' ($answer -eq "trix $version") "'$answer'"
        $zips += New-Zip $old "$name.zip"
        Test-Zip $zips[1] $name ($programs + 'README.txt')
        Remove-Item -Recurse -Force -LiteralPath $old
    }

    # In the `<hash>  <name>` format of sha256sum, because the updaters read it and people
    # paste it.
    $sums = Join-Path $OutDir 'SHA256SUMS.txt'
    $lines = foreach ($zip in $zips) {
        "$((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLower())  $(Split-Path -Leaf $zip)`n"
    }
    Write-Text $sums ($lines -join '')

    Write-Host ''
    if ($Release.skippedTests) {
        Write-Host "PACKED WITHOUT TESTS  ($script:Passed checks) -- NOT A RELEASE" -ForegroundColor Yellow
    }
    else { Write-Host "PACKED  ($script:Passed checks)" -ForegroundColor Green }
    Write-Host 'Nothing was committed, tagged or pushed. Attach ALL of these to the release:'
    foreach ($file in $zips + $sums) { Write-Host "  $file" }
    if ($WithoutTrix1) { Write-Host 'Trix 1.x will not be told of this one.' -ForegroundColor Yellow }
}

if ($FromStage) {
    # What it is comes from the first half and not from the command line, so a typing
    # mistake cannot give somebody else's build another name.
    $manifest = Join-Path $StageDir 'release.json'
    if (-not (Test-Path -LiteralPath $manifest)) {
        throw "no release.json in $StageDir -- that is not a folder a -StageOnly run left behind."
    }
    Complete-Package $StageDir (Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json)
    exit 0
}

Push-Location $RepoRoot
try {
    Write-Host ''
    Write-Host 'Version and working tree' -ForegroundColor Cyan

    # The one place the version is written down. There is no parameter for it: one that is
    # typed by hand is how a zip gets named for a build it does not contain.
    $found = [regex]::Match((Get-Content -LiteralPath 'Cargo.toml' -Raw), '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
    Require 'Cargo.toml declares a version' $found.Success 'no [workspace.package] version = "..."'
    $Version = $found.Groups[1].Value
    Write-Host "         version: $Version"

    # A trial of 2.1.0 calls itself 2.1.0-dev.
    $named = $Version -replace '-.*$'
    $readme = Get-Content -LiteralPath 'docs\ship\README.txt' -Raw
    Require 'the README that ships names this version' ($readme -match [regex]::Escape($named)) `
        "docs\ship\README.txt never mentions $named -- it probably still describes the release before"

    $dirty = @(git status --porcelain).Count
    if ($AllowDirty) {
        Write-Host "  [SKIP] the working tree is clean -- -AllowDirty, $dirty uncommitted change(s)" -ForegroundColor Yellow
    }
    else {
        Require 'the working tree is clean' ($dirty -eq 0) "$dirty uncommitted change(s). Commit them, or pass -AllowDirty for a trial."
    }

    Write-Host ''
    Write-Host 'Tests' -ForegroundColor Cyan
    if ($SkipTests) { Write-Host '  [SKIP] all of them -- -SkipTests' -ForegroundColor Yellow }
    else {
        # Not piped: see above. All of them, so that one red run on GitHub names
        # everything that is wrong.
        cargo test --workspace --locked --no-fail-fast
        Require 'cargo test --workspace' ($LASTEXITCODE -eq 0) "exit code $LASTEXITCODE"
    }

    Write-Host ''
    Write-Host 'Build and stage' -ForegroundColor Cyan
    cargo build --release --locked -p trix-app
    Require 'cargo build --release' ($LASTEXITCODE -eq 0) "exit code $LASTEXITCODE"
    # After the build, because it reads the licences of what that has downloaded.
    & (Join-Path $PSScriptRoot 'notices.ps1') -Check
    Require 'THIRD-PARTY-NOTICES.txt names every library in it' ($LASTEXITCODE -eq 0) 'run scripts\notices.ps1'

    $suffix = ''
    if ($SkipTests) { $suffix += '-untested' }
    if ($AllowDirty -and $dirty -gt 0) { $suffix += '-dirty' }

    # Only a folder this script has made up, on a run that also packs, is its own to delete.
    $work = if ($StageDir) { $StageDir } else { Join-Path $env:TEMP "trix-ship-$([guid]::NewGuid().ToString('N'))" }
    $isOurs = -not $StageDir -and -not $StageOnly
    $stage = Join-Path $work 'Trix'
    $null = New-Item -ItemType Directory -Force $stage
    try {
        Copy-Item -LiteralPath 'target\release\Trix.exe' (Join-Path $stage 'Trix.exe') -Force
        $text = $readme.TrimEnd() + "`n`n`n" + [System.IO.File]::ReadAllText((Join-Path $RepoRoot 'THIRD-PARTY-NOTICES.txt'))
        Write-Text (Join-Path $stage 'README.txt') (($text -replace "`r`n", "`n") -replace "`n", "`r`n")
        $release = [PSCustomObject]@{ version = $Version; suffix = $suffix; skippedTests = [bool]$SkipTests }
        Write-Text (Join-Path $work 'release.json') ($release | ConvertTo-Json)

        if ($StageOnly) {
            Test-Program (Join-Path $stage 'Trix.exe') $Version
            Write-Host ''
            Write-Host "STAGED, NOT PACKED  ($script:Passed checks)" -ForegroundColor Green
            Write-Host "Sign $stage\Trix.exe, then:"
            Write-Host "  scripts\ship-zip.ps1 -FromStage -StageDir $work -OutDir <folder>"
            exit 0
        }
        Complete-Package $work $release
    }
    finally {
        if ($isOurs) { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
    }
}
finally { Pop-Location }
