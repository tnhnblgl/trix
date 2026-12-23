<#
.SYNOPSIS
    Writes THIRD-PARTY-NOTICES.txt: whose work is in Trix.exe, and under which licences.

.DESCRIPTION
    Nearly all of those licences ask for their notice in every copy of the program, so
    ship-zip.ps1 puts this file at the end of the README that ships, and refuses to build
    a zip while it is out of date.

    The part about the icons comes from docs\ship\icons-notice.txt. The rest comes from
    what cargo links into Trix.exe, and from the licence files of those libraries on this
    computer. Of several licences the one that asks for least is taken: that is Apache-2.0,
    whose text has to be there once, while every MIT library wants its own copyright line.

    A licence this has never seen ends the run. Somebody has to read it first.

.PARAMETER Check
    Changes nothing, and fails if the file is out of date.
#>
[CmdletBinding()]
param([switch]$Check)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# The file has to come out the same on every computer. And on a Turkish one, `license`
# does not match LICENSE: a small I has no dot there.
[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture

$RepoRoot = Split-Path -Parent $PSScriptRoot
$target = Join-Path $RepoRoot 'THIRD-PARTY-NOTICES.txt'

# Everything that ends up in the program. Macros do not: they are gone once it is built.
Push-Location $RepoRoot
try {
    $tree = cargo tree --locked -p trix-app --edges normal,no-proc-macro --target x86_64-pc-windows-msvc --prefix none --format '{p}|{l}'
    if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed' }
}
finally { Pop-Location }
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$registries = @(Get-ChildItem -LiteralPath (Join-Path $cargo 'registry\src') -Directory)

$libraries = foreach ($line in $tree | ForEach-Object { $_ -replace ' \(\*\)' } | Sort-Object -Unique) {
    if ($line -notmatch '^(?<name>\S+) v(?<version>[^\s|]+)(?: \((?<path>[^)|]+)\))?\|(?<licence>.*)$') { throw "cannot read '$line'" }
    $it = $Matches
    if ($it.name -like 'trix-*') { continue }
    $folder = if ($it.ContainsKey('path')) { $it.path }
    else {
        $registries | ForEach-Object { Join-Path $_.FullName "$($it.name)-$($it.version)" } |
            Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    if (-not $folder) { throw "the source of $($it.name) $($it.version) is not here. Build Trix once." }
    # Two ways to write the same thing.
    $licence = $it.licence -replace '/', ' OR '
    $kind = switch -Regex ($licence) {
        ' AND ' { throw "$($it.name) is under '$licence', which needs a look" }
        'Apache-2\.0' { 'Apache-2.0'; break }
        'Unlicense' { 'Unlicense'; break }
        '^(MIT|Zlib|ISC|BSD-2-Clause|BSD-3-Clause|Unicode-3\.0|CDLA-Permissive-2\.0)$' { $licence; break }
        default { throw "$($it.name) is under '$licence', which nobody has read yet" }
    }
    [PSCustomObject]@{ Name = $it.name; Version = $it.version; Folder = $folder; Kind = $kind }
}

function Read-Text { param([string]$Path) [System.IO.File]::ReadAllText($Path) -replace "`r`n", "`n" }

# Its licence, and not the one of something else it carries along in a folder.
function Get-Licence {
    param($Library)
    $files = @(Get-ChildItem -LiteralPath $Library.Folder -File | Where-Object { $_.Name -match '^(licen[sc]e|copying|copyright)' } | Sort-Object Name)
    $its = @($files | Where-Object { $_.Name -match ($Library.Kind -replace '-.*$') }) + $files | Select-Object -First 1
    if ($its) { (Read-Text $its.FullName).Trim() }
}

function Get-Copyright {
    param($Library)
    $lines = @((Get-Licence $Library) -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '^(Copyright|\(c\))\b.*(\d{4}|\bby\b)' })
    if ($lines.Count -gt 0) { return $lines }
    # It has no such file, or nobody is named in it.
    $authors = [regex]::Match((Read-Text (Join-Path $Library.Folder 'Cargo.toml')), '(?ms)^authors = \[(.*?)\]').Groups[1].Value
    $names = @([regex]::Matches($authors, '"([^"<]+)') | ForEach-Object { $_.Groups[1].Value.Trim() })
    "Copyright (c) $(if ($names.Count -gt 0) { $names -join ', ' } else { "the authors of $($Library.Name)" })"
}

# Names one after the other, in lines that fit into Notepad.
function Join-Lines {
    param([string[]]$Words)
    $lines = New-Object System.Collections.Generic.List[string]
    $line = ' '
    foreach ($word in $Words) {
        if ($line.Length + $word.Length -gt 71) { $lines.Add($line); $line = ' ' }
        $line += " $word"
    }
    $lines.Add($line)
    $lines -join "`n"
}
function Get-Names { param($Of) $names = @($Of | ForEach-Object { "$($_.Name) $($_.Version)" }); Join-Lines @(for ($i = 0; $i -lt $names.Count; $i++) { $names[$i] + $(if ($i + 1 -lt $names.Count) { ',' }) }) }

$rule = '-' * 72
$text = New-Object System.Text.StringBuilder
# What is written down in this script has the line endings that git gave it, and on
# GitHub's computer those are the ones of Windows.
function Add { param([string]$Block) $null = $text.Append(($Block -replace "`r`n", "`n").Trim("`n")).Append("`n`n") }
function Add-Title { param([string]$Title) Add "$rule`n$Title`n$rule" }

Add (Read-Text (Join-Path $RepoRoot 'docs\ship\icons-notice.txt'))
Add-Title @"
Libraries

Trix contains the following $(@($libraries).Count) libraries, as they are published on
https://crates.io. One of them, gpui_platform_windows, was changed for
Trix: https://github.com/tnhnblgl/trix, in the folder vendor.
"@

$apache = @($libraries | Where-Object { $_.Kind -eq 'Apache-2.0' })
Add "Under the Apache License 2.0:`n`n$(Get-Names $apache)"
Add (Read-Text (Join-Path $RepoRoot 'vendor\gpui_platform_windows\LICENSE-APACHE'))
foreach ($library in $apache) {
    foreach ($file in Get-ChildItem -LiteralPath $library.Folder -File -Filter 'NOTICE*') {
        Add "$rule`nThe notice of $($library.Name):`n`n$((Read-Text $file.FullName).Trim())"
    }
}

$mit = @($libraries | Where-Object { $_.Kind -eq 'MIT' })
$whose = foreach ($library in $mit) {
    "$($library.Name) $($library.Version)`n" + ((@(Get-Copyright $library) | ForEach-Object { "    $_" }) -join "`n")
}
Add-Title 'Under the MIT License:'
Add ($whose -join "`n")
Add @'
Permission is hereby granted, free of charge, to any person obtaining a
copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
'@

# The others are few, and not all of them have the same words. Those that do share them.
foreach ($kind in @($libraries | Where-Object { $_.Kind -notin 'Apache-2.0', 'MIT', 'Unlicense' }).Kind | Sort-Object -Unique) {
    $texts = [ordered]@{}
    foreach ($library in $libraries | Where-Object { $_.Kind -eq $kind }) {
        $licence = Get-Licence $library
        if (-not $licence) { throw "there is no licence file in $($library.Folder)" }
        $words = $licence -replace '\s+', ' '
        if (-not $texts.Contains($words)) { $texts[$words] = @() }
        $texts[$words] += $library
    }
    foreach ($same in $texts.Values) {
        Add-Title "Under the ${kind} licence:`n`n$(Get-Names $same)"
        Add (Get-Licence @($same)[0])
    }
}

$free = @($libraries | Where-Object { $_.Kind -eq 'Unlicense' })
if ($free.Count -gt 0) { Add-Title "Given away by their authors (Unlicense):`n`n$(Get-Names $free)" }

$new = $text.ToString().TrimEnd() + "`n"
$is = if (Test-Path -LiteralPath $target) { Read-Text $target } else { '' }
if ($new -ceq $is) { Write-Host "THIRD-PARTY-NOTICES.txt is up to date  [$(@($libraries).Count) libraries]"; exit 0 }
if ($Check) {
    Write-Host 'THIRD-PARTY-NOTICES.txt is out of date. Run scripts\notices.ps1 and look at what has changed.' -ForegroundColor Red
    $before = @($is -split "`n"); $now = @($new -split "`n")
    $at = 0
    while ($at -lt $before.Count -and $at -lt $now.Count -and $before[$at] -ceq $now[$at]) { $at++ }
    function Show { param($Lines) if ($at -lt $Lines.Count) { ConvertTo-Json $Lines[$at] } else { 'nothing' } }
    Write-Host "Line $($at + 1) says $(Show $before) and should say $(Show $now)."
    exit 1
}
[System.IO.File]::WriteAllText($target, $new, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "wrote THIRD-PARTY-NOTICES.txt  [$(@($libraries).Count) libraries, $([math]::Round($new.Length / 1KB)) KB]"
