# The file under crates\ that was written last. Every gate compares the program it is
# about to try out with it: one that is older than the source proves nothing about it.
# By time and not by version, because forgetting to build changes no version.
function Get-NewestSourceFile {
    param([Parameter(Mandatory)][string]$RepoRoot)
    $newest = Get-ChildItem -Path (Join-Path $RepoRoot 'crates') -Recurse -Include *.rs, Cargo.toml -File |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($null -eq $newest) { throw "no source under $RepoRoot\crates" }
    $newest
}
