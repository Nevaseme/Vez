# SPDX-License-Identifier: GPL-3.0-or-later
# Isolated GPUI tests. Calculation is opt-in and downloads the pinned plot wheels.
function Wait-ToolRow([string]$Label,[int]$Seconds=12){
    Wait-PreviewControl "tool row $Label" {
        Get-PreviewElements | Where-Object Name -match $Label | Select-Object -First 1
    } $Seconds
}
function Invoke-ToolRow([string]$Label,[int]$Seconds=12){
    $row=Wait-ToolRow $Label $Seconds
    Write-Host "Choose $($row.Name)"
    $app.Click($row.X,$row.Y)
    Start-Sleep -Milliseconds 220
    $app.CheckAlive($row.Name)
}
function New-ResearchPaper {
    '[{"bindings":{"f3":"editor::SelectAll","f4":"workspace::Save","f5":"editor::Undo","f6":"vez::Chemistry","f8":"vez::ResearchTools","f12":"editor::MoveToEnd"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA -Force | Out-Null
    if($calculation){
        if(!$RuntimeZip -or (Get-FileHash -LiteralPath $RuntimeZip).Hash -ne '52b9775fe08eb7344068fb2ea161482cd78fdccbbe921603271cd60aaaec5964'){
            throw 'Calculation requires the pinned CPython 3.14.11 embedded x64 runtime'
        }
        Expand-Archive -LiteralPath $RuntimeZip -DestinationPath "$test\local\Programs\Python\Python314"
        [IO.File]::WriteAllText($paper,(@('// vez-research-v1 {"mode":"line"}','//|x,y','//|1,3','//|2,4','//|3,8','// vez-result','Old result','// vez-end','') -join [char]10))
    }else{
        [IO.File]::WriteAllText($paper,'エタノール'+[char]10)
    }
}
function Test-ResearchPaper {
    $known=$app.EditorWindows()
    $app.Resize(1060,790)
    Start-Sleep -Milliseconds 350
    $initial=[IO.File]::ReadAllText($paper).TrimEnd()
    $app.Key(114)
    if($calculation){
        $app.Key(119)
        Invoke-ToolRow '^Install and enable'
        Invoke-ToolRow '^Run$' 360
        Invoke-ToolRow '^Insert figure$' 50
        Wait-ToolRow '^Include input' | Out-Null
        $app.Key(27)
        Start-Sleep -Milliseconds 250
        if(Get-ChildItem -LiteralPath "$test\paper" -Recurse -Filter '*.svg'){throw 'Cancelling left a figure behind'}
        $app.Key(114)
        $app.Key(119)
        Invoke-ToolRow '^(Enable and use|Use tool)$'
        Invoke-ToolRow '^Run$'
        Invoke-ToolRow '^Insert figure$' 50
        Invoke-ToolRow '^Include input'
        Start-Sleep -Milliseconds 350
        $app.Key(115)
        Wait-PreviewControl 'saved research block with data and SVG' {
            $text=Read-PreviewFixture $paper
            if($null -eq $text){return $false}
            $text.Contains('//|2,4') -and $text.Contains('// vez-end') -and !$text.Contains('Old result') -and $text -match 'figure-[a-f0-9]{20}\.svg'
        } | Out-Null
        $files=@(Get-ChildItem -LiteralPath "$test\paper" -Recurse -Filter '*.svg')
        if($files.Count -ne 1 -or !$files[0].Name.Contains((Get-FileHash -LiteralPath $files[0].FullName).Hash.Substring(0,20).ToLowerInvariant())){throw 'Missing or modified figure'}
    }else{
        $app.Key(117)
        foreach($row in '^Structure$','^Use selection$','^Monochrome$','^Insert editable Typst$'){Invoke-ToolRow $row}
        $app.Key(115)
        Wait-PreviewControl 'saved structure and import' {
            $text=Read-PreviewFixture $paper
            if($null -eq $text){return $false}
            $text.Contains('#import') -and $text.Contains('typed-smiles') -and $text.Contains('#smiles("CCO")') -and !$text.Contains($initial)
        } | Out-Null
        # Undo the expression and its import in one transaction.
    }
    Start-Sleep -Milliseconds 350
    $app.Key(116)
    Start-Sleep -Milliseconds 250
    $app.Key(115)
    Wait-PreviewControl 'undo in one transaction' {([string](Read-PreviewFixture $paper)).TrimEnd() -ceq $initial} | Out-Null
    if(!$calculation){
        $app.Key(114)
        $app.Key(117)
        foreach($row in '^Structure$','^Use selection$','^Color$','^Insert editable Typst$'){Invoke-ToolRow $row}
        $app.Key(123) # Move inside the generated call, before its closing parenthesis.
        $app.Key(37)
        $app.Key(37)
        $app.Key(117)
        Invoke-ToolRow '^Molecular formula$'
        Invoke-ToolRow '^Enter a name or SMILES$'
        Invoke-EditorButton '^Continue$'
        Invoke-ToolRow '^Insert editable Typst$'
        $app.Key(115)
        Wait-PreviewControl 'reopened structure replaced at the caret' {
            $text=Read-PreviewFixture $paper
            if($null -eq $text){return $false}
            $text.Contains('#mol-formula("CCO")') -and !$text.Contains('#smiles(')
        } | Out-Null
    }
    if(@($app.EditorWindows() | Where-Object {$_ -notin $known}).Count){throw 'Unexpected research window'}
    Write-Host "PASS native $Only insert, reopen, one-step undo and no extra window"
}
