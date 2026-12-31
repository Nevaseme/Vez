# SPDX-License-Identifier: GPL-3.0-or-later
# Use the same private desktop as PreviewClicks. Do not inspect real user windows.
function New-LiveCachePaper {
    '[{"bindings":{"f2":"editor::Delete","f4":["editor::MoveToEndOfLine",{"stop_at_soft_wraps":false}],"f5":"workspace::ActivatePaneRight","f6":"editor::SelectToEnd","f7":"pane::ActivatePreviousItem","f8":"typst::OpenPreviewToTheSide","f9":"workspace::NewFile","f11":"editor::MoveToBeginning","f12":"editor::MoveToEnd"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
    $pages=foreach($n in 1..40) {
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ Page $n" + ' $a^2 + b^2$' + " #table(columns: 2, [Value], [$n])"
    }
    [IO.File]::WriteAllText($paper,($pages -join "`n#pagebreak()`n")+"`nFinal results")
}
function Test-LiveCache {
    function Find-Live([string]$pattern) {
        Select-String -LiteralPath $log -Pattern $pattern
    }
    function Wait-Live([string]$pattern,[int]$skip=0) {
        Wait-PreviewControl $pattern { @(Find-Live $pattern).Count -gt $skip } 40 | Out-Null
    }
    function Measure-Private([string]$label){
        $samples=for($i=0;$i -lt 7;$i++){
            Start-Sleep -Milliseconds 100
            (Get-Process -Id $app.pid).PrivateMemorySize64
        }
        Write-Host "$label editor Private Bytes median $(@($samples | Sort-Object)[3])"
    }
    Wait-Live 'tinymist/compileStatus'
    $app.Key(119)
    $first='Live paint rev=\d+ page=1 '
    Wait-Live $first
    Wait-Live 'Live rendered page 1/40 '
    Measure-Private '40 pages'
    $app.Key(122)
    Start-Sleep -Milliseconds 450
    $latency=foreach($n in 1..15){
        $before=@(Find-Live $first).Count
        $start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        $app.Key(113)
        Start-Sleep -Milliseconds 380
        Wait-Live $first $before
        $line=@(Find-Live $first)[$before].Line
        if($line -notmatch ' ms=(\d+)'){throw "Missing paint timestamp $line"}
        [long]$Matches[1]-$start
    }
    $samples=@($latency | Select-Object -Skip 3 | Sort-Object)
    Write-Host "Input to paint median $(($samples[5]+$samples[6])/2) ms, n=$($samples.Count), samples $($samples -join ', ')"
    # Navigate to a neighboring page and the end, then return to the first.
    $app.Key(40)
    $app.Key(40)
    $app.Key(39)
    Wait-Live 'Live paint rev=\d+ page=2 '
    $app.Key(123)
    Wait-Live 'Live paint rev=\d+ page=40 '
    $before=@(Find-Live $first).Count
    $app.Key(122)
    Wait-Live $first $before
    Measure-Private 'After round trip'
    $app.Key(115)
    $app.Key(117)
    $app.Key(113)
    Wait-Live 'Live cache event=viewport total=1 pages=1 '
    Measure-Private '1 page'
    $before=@(Find-Live $first).Count
    $app.Key(116)
    Start-Sleep -Milliseconds 250
    $app.Key(120)
    Wait-Live 'Live cache event=hidden total=1 pages=0 bytes=0'
    Measure-Private 'Hidden'
    $app.Key(118)
    Wait-Live $first $before
    $caches=@(Find-Live 'Live cache event=(?:viewport|prefetch) total=(\d+) pages=(\d+) bytes=(\d+)' | ForEach-Object {
        $g=$_.Matches[0].Groups
        [pscustomobject]@{Total=[int]$g[1].Value; Pages=[int]$g[2].Value; Bytes=[long]$g[3].Value}
    })
    $peak=($caches | Where-Object Total -eq 40 | Measure-Object -Property Bytes -Maximum).Maximum
    $single=($caches | Where-Object Total -eq 1 | Select-Object -Last 1).Bytes
    if(!$peak -or !$single){throw 'Missing cache samples'}
    Write-Host "PASS raster bytes 40 pages (peak) $peak, 1 page $single, hidden 0, resumed after switching tabs"
    if($single*2 -gt $peak){throw 'Retained more than half the 40-page peak'}
}
