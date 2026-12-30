# SPDX-License-Identifier: GPL-3.0-or-later
# Whole-line anchors tolerate indentation changes. Never guess between
# multiple candidates or ignore whitespace inside a Rust string literal.
function Add-At([string]$Body, [string]$Anchor, [string]$Addition, [switch]$Before) {
    $where = $Body.IndexOf($Anchor, [StringComparison]::Ordinal)
    $length = $Anchor.Length
    if ($where -lt 0 -and $Anchor -match '^[ \t]+\S') {
        $lines = foreach ($line in $Anchor.Split([char]10)) {
            '[ \t]*' + [regex]::Escape($line.Trim()) + '[ \t]*'
        }
        $pattern = '(?m)^' + ($lines -join '\n') + '$'
        $hits = [regex]::Matches($Body, $pattern)
        if ($hits.Count -eq 1) {
            $where = $hits[0].Index
            $length = $hits[0].Length
        }
    } elseif ($where -ne $Body.LastIndexOf($Anchor, [StringComparison]::Ordinal)) {
        $where = -1
    }
    if ($where -lt 0) {
        throw "Upstream changed: expected exactly one occurrence of $Anchor"
    }
    if (!$Before) { $where += $length }
    return $Body.Insert($where, $Addition)
}

function Add-CrateDependency([string]$Body, [string]$Name, [string]$Declaration) {
    $section = [regex]::Match($Body, '(?ms)^\[dependencies\][ \t]*\n(?<deps>.*?)(?=^\[|\z)')
    if (!$section.Success) { throw 'Missing Cargo dependencies section' }
    if ($section.Groups['deps'].Value -cmatch ('(?m)^[ \t]*'+[regex]::Escape($Name)+'(?:\.workspace)?[ \t]*=')) {
        return $Body
    }
    return $Body.Insert($section.Groups['deps'].Index, $Declaration + [char]10)
}
