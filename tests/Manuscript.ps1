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
    Select-EvidenceRow '(Recorded|Located) excerpt.+original\.pdf.+Page 2.+1\.3'
    Wait-PreviewControl 'reference PDF tab' { $app.Titles().Contains('original.pdf') } 16 | Out-Null
    Wait-PreviewControl 'reference PDF at the recorded page' { Get-EditorButton '^2 / 2$' } 25 | Out-Null
    if($pdfArgs -contains '--layout'){
        $proof=(Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json).findings[0].evidence
        if($proof.quoteStatus -ne 'found' -or $proof.pdfBounds.Count -ne 4){throw 'Original excerpt not located'}
        $coords=($proof.pdfBounds | ForEach-Object {([double]$_).ToString('F2',[Globalization.CultureInfo]::InvariantCulture)}) -join ','
        Wait-PreviewControl 'painted excerpt matches CLI points' {
            Select-String -LiteralPath $log -SimpleMatch "PDF excerpt frame page 2 at $coords" -Quiet
        } 20 | Out-Null
        Write-Host 'PASS verified excerpt rectangle on the reference PDF'
    }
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
        $text=Read-PreviewFixture $paper
        $null -ne $text -and $text.Contains('#box[1.3]') -and $text.Contains('#box[4]')
    } | Out-Null
    # A standalone report has no PDF quote worker. Zed compares under
    # current conditions and must agree with the bundled CLI in both modes.
    $bundled=& "$slotDir\app\vez.exe" check $paper --tinymist $server @pdfArgs --json --compare $reportPath | ConvertFrom-Json
    $expected=if($pdfArgs -contains '--layout'){'resolved'}else{'recheck'}
    if($LASTEXITCODE -or !$bundled.conditions.pdfQuote -or @($bundled.comparison | Where-Object change -eq $expected).Count -ne 2 -or
        @($bundled.findings | Where-Object state -eq consistent).Count -ne 2){
        throw 'Bundled CLI did not confirm the new values and inspection conditions'
    }
    Open-EvidenceReport 117
    Wait-PreviewControl 'Zed comparison' {
        $labels=@((Get-PreviewElements).Name)
        ($labels -match "$expected.+speed.+Values match").Count -and ($labels -match "$expected.+result.+Values match").Count
    } 25 | Out-Null
    $result=& $Cli check $paper --tinymist $server @pdfArgs --json --compare $reportPath | ConvertFrom-Json
    if($LASTEXITCODE -or ($result.comparison | Where-Object change -eq resolved).Count -ne 2){
        throw 'CLI did not confirm both corrections'
    }
    Write-Host 'PASS CLI report, original PDF, data, two edits and comparison in Zed and CLI'
}
