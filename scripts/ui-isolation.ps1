# Spec 3.2: the window may not depend on trix-core, directly or transitively:
# neither trix-window nor the trix-client under it. trix-window may not depend on
# trix-daemon either. The two end up in one program, so nothing but this keeps
# them apart.
#
# This is the only automated thing standing between the published control
# protocol and a first-party UI that quietly grows privileged access. Once the
# UI can call into the engine, every gap in the protocol stops being a bug
# somebody has to fix and starts being an inconvenience somebody can route
# around -- and a third-party UI, which has no such shortcut, becomes a
# second-class client. The rule is cheap to keep and impossible to restore
# after it has been broken for a release.
#
# And the recorder may not speak to the internet. What sends a clip to Discord, or
# asks Steam about a game, is a program of its own, which it starts: trix-share. The
# same Trix.exe holds all of them, so here, too, nothing but this keeps them apart.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $rules = @(
        @{ Crate = 'trix-client'; Forbidden = 'trix-core' }
        @{ Crate = 'trix-window'; Forbidden = 'trix-core' }
        @{ Crate = 'trix-window'; Forbidden = 'trix-daemon' }
        @{ Crate = 'trix-window'; Forbidden = 'trix-share' }
        @{ Crate = 'trix-daemon'; Forbidden = 'trix-share' }
        @{ Crate = 'trix-daemon'; Forbidden = 'ureq' }
    )
    $broken = $false
    foreach ($rule in $rules) {
        # -e no-dev: a dev-dependency on the engine in a test would be a
        # different (and much smaller) problem than the shipped binary linking it.
        #
        # No `2>&1`: under 'Stop', PowerShell 5.1 turns anything cargo says on
        # stderr into a failure, and an editor running cargo at the same moment
        # is enough to make it say "waiting for file lock". Unredirected, it
        # goes to the console, where a real error is wanted anyway.
        $tree = & cargo tree -p $rule.Crate -e no-dev --prefix none
        if ($LASTEXITCODE -ne 0) {
            Write-Host "FAIL: cargo tree failed for $($rule.Crate)"
            exit 1
        }

        # The whole package name, so that `trix-core` is not found in a longer one.
        $offenders = @($tree | Where-Object { $_ -match "^$([regex]::Escape($rule.Forbidden)) v" } | Select-Object -Unique)
        if ($offenders.Count -gt 0) {
            Write-Host "FAIL: $($rule.Crate) depends on $($rule.Forbidden)"
            $offenders | ForEach-Object { Write-Host "  $_" }
            $broken = $true
        }
        else {
            Write-Host "OK: $($rule.Crate) does not depend on $($rule.Forbidden)"
        }
    }
    if ($broken) { exit 1 }
    exit 0
}
finally {
    Pop-Location
}
