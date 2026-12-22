# Spec 3.2: no window may depend on trix-core, directly or transitively: neither
# trix-ui, nor trix-window, which replaces it in 2.0, nor the trix-client under
# both. trix-window may not depend on trix-daemon either. The two end up in one
# program, so nothing but this keeps them apart. And what 2.0 is built on may not
# depend on Tauri, or it would carry a second UI toolkit along.
#
# This is the only automated thing standing between the published control
# protocol and a first-party UI that quietly grows privileged access. Once the
# UI can call into the engine, every gap in the protocol stops being a bug
# somebody has to fix and starts being an inconvenience somebody can route
# around -- and a third-party UI, which has no such shortcut, becomes a
# second-class client. The rule is cheap to keep and impossible to restore
# after it has been broken for a release.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $rules = @(
        @{ Crate = 'trix-ui'; Forbidden = 'trix-core' }
        @{ Crate = 'trix-client'; Forbidden = 'trix-core' }
        @{ Crate = 'trix-client'; Forbidden = 'tauri' }
        @{ Crate = 'trix-window'; Forbidden = 'trix-core' }
        @{ Crate = 'trix-window'; Forbidden = 'trix-daemon' }
        @{ Crate = 'trix-window'; Forbidden = 'tauri' }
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

        # The whole package name, so that `tauri` is not found in `tauri-utils`.
        $offenders = @($tree | Where-Object { $_ -match "^$([regex]::Escape($rule.Forbidden)) v" } | Select-Object -Unique)
        if ($offenders.Count -gt 0) {
            Write-Host "FAIL: $($rule.Crate) depends on $($rule.Forbidden) (spec 3.2)"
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
