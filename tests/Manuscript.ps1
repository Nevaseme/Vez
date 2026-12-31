# SPDX-License-Identifier: GPL-3.0-or-later
# Private desktop only. The fixture and the CLI run without a manager or TypstTools.
function New-EvidencePaper {
    if (!$Cli) { throw 'Specify the standalone CLI with -Cli.' }
    $dir=Split-Path $paper
    [IO.File]::WriteAllText("$dir\original.typ","Reference#pagebreak()Control group: 1.3 times.")
    & $Cli compile "$dir\original.typ" -o "$dir\original.pdf" --tinymist $server
    if($LASTEXITCODE){throw 'Could not create reference PDF'}
    $hash=(Get-FileHash -LiteralPath "$dir\original.pdf").Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$dir\measurements.csv","x,y`n1,2`n2,4`n")
    [IO.File]::WriteAllText("$dir\refs.bib",'@book{a/b, author={Example}, title={Study}, year={2020}}')
    # A single delete at each selected number corrects the claim.
    [IO.File]::WriteAllText($paper,(@(
        '= Results'
        'Rate #box[31.3] <rate> times #cite(label("a/b"))'
        ''
        'Measured #box[24] <measured>'
        '#bibliography("refs.bib")'
    ) -join [Environment]::NewLine))
    $config=@{schema=1;checks=@(
        @{id='speed';anchor='rate';cite='a/b';pdf='original.pdf';page=2;quote='Control group: 1.3 times.';value='1.3';sha256=$hash},
        @{id='result';anchor='measured';csv='measurements.csv';row=3;column=2}
    )}
    $config | ConvertTo-Json -Depth 6 | Set-Content "$dir\main.vez.json" -Encoding utf8NoBOM
    [IO.File]::WriteAllText("$dir\submission.json",'{"schema":1,"requiredHeadings":["Results"],"maxCharacters":100}')
    $script:pdfArgs=@(
        '--profile'
        'submission.json'
        if(Test-Path -LiteralPath (Join-Path (Split-Path $Cli) 'vez-pdf.exe')){'--layout'}
    )
    & $Cli check $paper --tinymist $server @pdfArgs --json > $reportPath
    if($LASTEXITCODE){throw 'Could not inspect the original claims'}
    '[{"bindings":{"f8":"vez::CheckManuscript","f7":"vez::OpenManuscriptReport","f6":"vez::CompareManuscriptReport","f5":"pane::ActivatePreviousItem","f4":"workspace::Save","f2":"editor::Delete"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
}
function Open-EvidenceReport([int]$Key) {
    $app.Key($Key)
    Wait-PreviewControl 'select CLI report' { $app.ChooseReport($reportPath) } | Out-Null
}
function Select-EvidenceRow([string]$Pattern){
    $row=Wait-PreviewControl $Pattern {
        Get-PreviewElements | Where-Object Name -match $Pattern | Select-Object -First 1
    } 25
    Write-Host "Selecting $($row.Name)"
    $app.Click($row.X,$row.Y)
    Wait-PreviewControl 'report closed' { !(Get-PreviewElements | Where-Object Name -match $Pattern) } | Out-Null
    Start-Sleep -Milliseconds 500
}
function Test-EvidencePaper {
    Open-EvidenceReport 118
    Select-EvidenceRow 'Recorded excerpt.+original\.pdf.+Page 2.+1\.3'
    Wait-PreviewControl 'reference PDF tab' { $app.Titles().Contains('original.pdf') } 16 | Out-Null
    Wait-PreviewControl 'reference PDF at the recorded page' { Get-EditorButton '^2 / 2$' } 25 | Out-Null
    Write-Host 'Opened the selected reference PDF at page 2 in the active workspace'
    $app.Key(116)
    Wait-PreviewControl 'back to manuscript' { Get-EditorButton '^Language: Typst$' } | Out-Null
    $app.Key(119)
    Select-EvidenceRow 'CSV.+measurements\.csv:3:3'
    Wait-PreviewControl 'measurement data tab' { $app.Titles().Contains('measurements.csv') } | Out-Null
    $app.Key(116)
    Wait-PreviewControl 'back to manuscript' { Get-EditorButton '^Language: Typst$' } | Out-Null
    foreach($pattern in 'Review value.+Citation speed','Review value.+Measurement result'){
        $app.Key(119)
        Select-EvidenceRow $pattern
        $app.Key(113)
        Start-Sleep -Milliseconds 400
    }
    $app.Key(115)
    Wait-PreviewControl 'save corrected values' {
        $text=[IO.File]::ReadAllText($paper)
        $text.Contains('#box[1.3]') -and $text.Contains('#box[4]')
    } | Out-Null
    Open-EvidenceReport 117
    Wait-PreviewControl 'Zed comparison' {
        $labels=@((Get-PreviewElements).Name)
        ($labels -match 'Resolved.+speed').Count -and ($labels -match 'Resolved.+result').Count
    } 25 | Out-Null
    $result=& $Cli check $paper --tinymist $server @pdfArgs --json --compare $reportPath | ConvertFrom-Json
    if($LASTEXITCODE -or ($result.comparison | Where-Object change -eq resolved).Count -ne 2){
        throw 'CLI did not confirm both corrections'
    }
    Write-Host 'PASS CLI report, original PDF, data, two edits and comparison in Zed and CLI'
}
