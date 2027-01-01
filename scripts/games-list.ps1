# Makes the two lists of games anew that come with Trix, for the card on Discord:
# `games.txt` (which program is which game) and `steam.txt` (which number on Steam is a
# game, and where its logo is). Run it before a release, look at the diff, commit it.
#
# Two places are asked, both open to everybody and without an account: Discord for its
# list, and Steam for what each number on it is. Discord also lists tools without saying
# so; Steam does. That takes about two minutes.
#
# crates\trix-daemon\examples\make-games-list.rs then makes the lists out of it.
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $discord = 'target\discord.json'
    $steam = 'target\steam.txt'
    New-Item -ItemType Directory -Force target | Out-Null

    Invoke-WebRequest 'https://discord.com/api/v9/applications/detectable' -OutFile $discord -UseBasicParsing
    $numbers = @(& cargo run -q --locked -p trix-daemon --example make-games-list -- $discord)
    if ($LASTEXITCODE -ne 0 -or $numbers.Count -lt 10000) { throw "only $($numbers.Count) numbers on Discord's list" }
    Write-Host "$($numbers.Count) numbers to ask Steam about"

    # As many as fit into one address.
    $each = 150
    $lines = New-Object System.Collections.Generic.List[string]
    for ($from = 0; $from -lt $numbers.Count; $from += $each) {
        $some = $numbers[$from..([Math]::Min($from + $each, $numbers.Count) - 1)]
        $ids = ($some | ForEach-Object { "{`"appid`":$_}" }) -join ','
        $ask = "{`"ids`":[$ids],`"context`":{`"country_code`":`"US`"}}"
        $url = 'https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json=' + [Uri]::EscapeDataString($ask)
        for ($try = 1; ; $try++) {
            try { $answer = Invoke-RestMethod $url -TimeoutSec 60; break }
            catch { if ($try -eq 5) { throw }; Start-Sleep -Seconds (5 * $try) }
        }
        foreach ($item in $answer.response.store_items) {
            # Of one that is not in the store any more, or not yet, Discord's word has to do.
            if ($item.success -eq 1) { $lines.Add("$($item.appid) $([int]$item.type)") }
        }
        Start-Sleep -Milliseconds 300
    }
    Write-Host "$($lines.Count) of them are in the store"
    [IO.File]::WriteAllLines((Join-Path (Get-Location) $steam), $lines)

    & cargo run -q --locked -p trix-daemon --example make-games-list -- $discord $steam 'crates\trix-daemon\assets'
    if ($LASTEXITCODE -ne 0) { throw "make-games-list ended with $LASTEXITCODE" }
    Remove-Item $discord, $steam
    git diff --shortstat -- crates/trix-daemon/assets
}
finally {
    Pop-Location
}
