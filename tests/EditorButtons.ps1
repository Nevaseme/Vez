# SPDX-License-Identifier: GPL-3.0-or-later
# Select a visible control in the test application's UI Automation tree.
# Re-read bounds after each action because most controls are rebuilt.
function Get-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $buttons=@(Get-PreviewElements | Where-Object {
        $_.Type -eq "ControlType.$Type" -and $_.Name -match $Label
    } | Sort-Object Y,X)
    if($Index -lt $buttons.Count){$buttons[$Index]}
}
function Wait-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $attempt=@{number=0}
    $retry=[Diagnostics.Stopwatch]::StartNew()
    Wait-PreviewControl "$Type $Label" {
        $item=Get-EditorButton $Label $Type $Index
        if($item){return $item}
        if($retry.ElapsedMilliseconds -gt 900 -and !$inReader -and !$inSettings -and $Type -eq 'Button' -and !(Get-EditorButton '^(Live|Pages|Close|Configure Vez)$')){
            $app.Key(116)
            $app.Resize((2190+10*($attempt.number++ % 2)),1050)
            $retry.Restart()
        }
    }
}
function Invoke-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $button=Wait-EditorButton $Label $Type $Index
    if($inSettings){
        for($i=0;$i -lt 40;$i++){
            $direction=$app.ViewportY($button.X,$button.Y)
            if(!$direction){break}
            $app.Scroll($scrollX,$scrollY,$direction)
            Start-Sleep -Milliseconds 120
            $button=Wait-EditorButton $Label $Type $Index
        }
        if($direction){throw "Could not scroll to $Label"}
    }
    Invoke-ButtonClick $button
}
function Invoke-ButtonClick($Button){
    if(!$Button.Enabled){throw "Disabled control: $($Button.Name)"}
    Write-Host "Click $($Button.Name)"
    $app.Click($Button.X,$Button.Y)
    Start-Sleep -Milliseconds 220
    $app.CheckAlive($Button.Name)
}
function Invoke-ToolsEntry([string]$Name){
    $entry=Get-PreviewMenuEntry $Name
    Invoke-ButtonClick $entry
}
function Test-Zoom([string]$name){
    Invoke-EditorButton '^\d+%$'
    Invoke-EditorButton "^$name$" MenuItem
    if($name -eq '100%'){Wait-EditorButton '^100%$' | Out-Null}
}
function Wait-PreviewReady([switch]$Source) {
    $focus=[Diagnostics.Stopwatch]::StartNew()
    Wait-PreviewControl 'three-page document' {
        $ready=Get-EditorButton '^\d+ / 3$'
        if($ready){return $ready}
        if($Source -and $focus.ElapsedMilliseconds -gt 3000){
            if(Get-EditorButton '^Retry$'){
                Invoke-EditorButton '^Retry$'
            }elseif(!(Get-EditorButton '^Live$')){
                # On first launch the keymap can load after the editor.
                $app.Key(119)
                $app.FocusPreview()
            }
            $focus.Restart()
        }
    } 50 | Out-Null
}
function Test-PreviewButtons {
    Wait-EditorButton '^\d+ / 3$' | Out-Null
    Invoke-EditorButton '^Save PDF$'
    $picker=Wait-PreviewControl 'PDF picker' {
        $dialog=$app.Popup()
        if($dialog -ne [IntPtr]::Zero){$dialog}
    }
    $app.CloseDialog($picker)
    Wait-PreviewControl 'closed picker' { $app.Popup() -eq [IntPtr]::Zero } | Out-Null
    if(Test-Path -LiteralPath "$test\paper\main.pdf"){throw 'PDF exported despite cancellation'}
    Test-Zoom 'Fit page'
    Test-Zoom '100%'
    # Older builds don't give their icon-only controls accessible names.
    $namedIcons=Get-EditorButton '^Zoom in$'
    if(!$namedIcons -and $env:GITHUB_ACTIONS -eq 'true'){
        $namedIcons=Wait-EditorButton '^Zoom in$'
    }
    if($namedIcons){
        Invoke-EditorButton '^Zoom in$'
        Wait-EditorButton '^1[12]\d%$' | Out-Null
        Invoke-EditorButton '^Zoom out$'
        Wait-EditorButton '^100%$' | Out-Null
        Invoke-EditorButton '^Find \(Ctrl\+F\)$'
        Wait-EditorButton '^Find next$' | Out-Null
        Invoke-EditorButton '^Close$'
        $follow=Wait-EditorButton '^(Pause following|Return to cursor and resume following)$'
        Invoke-ButtonClick $follow
        $other=if($follow.Name -eq 'Pause following'){'Return to cursor and resume following'}else{'Pause following'}
        Invoke-EditorButton "^$other$"
        Wait-EditorButton ('^'+$follow.Name+'$') | Out-Null
    }else{Write-Warning 'No named zoom icons. Preview icon clicks were not exercised.'}
    Test-Zoom 'Fit width'
    Invoke-EditorButton '^1 / 3$'
    Wait-EditorButton '^Go to page$' | Out-Null
    Invoke-EditorButton '^Close$'
    foreach($name in 'Figures, tables & equations','Check document'){
        Invoke-ToolsEntry $name
        Invoke-EditorButton '^Refresh$'
        if($name -like 'Figures*'){
            foreach($filter in 'Figures','Tables','Equations','Headings','All'){
                Invoke-EditorButton "^$filter$"
            }
        }
        Invoke-EditorButton '^Close$'
        Wait-PreviewControl 'closing inspector' {!(Get-EditorButton '^Refresh$')} | Out-Null
    }
    Invoke-ToolsEntry 'Open in separate window'
    Wait-PreviewControl 'detached preview' { $app.Titles() -match 'Typst Preview' } | Out-Null
    Invoke-EditorButton '^Dock$'
    Wait-PreviewControl 'docked preview' { $app.Titles() -notmatch 'Typst Preview' } | Out-Null
    Invoke-ToolsEntry 'Preview document…'
    Invoke-ToolsEntry 'Show cursor once'
    Invoke-ToolsEntry 'Preview active file'
    Invoke-ToolsEntry 'Keep current document'
    Invoke-ToolsEntry 'Slide view'
    Wait-EditorButton '^\d+ / 3$' | Out-Null
    if($namedIcons){
        Invoke-EditorButton '^Next slide$'
        Wait-EditorButton '^2 / 3$' | Out-Null
        Invoke-EditorButton '^Previous slide$'
        Wait-EditorButton '^1 / 3$' | Out-Null
    }
    Invoke-ToolsEntry 'Document view'
    Wait-EditorButton '^\d+ / 3$' | Out-Null
    Invoke-ToolsEntry 'Refresh'
    Wait-EditorButton '^\d+ / 3$' | Out-Null
    $mode='Live'
    foreach($next in 'PDF','Draft','Live'){
        Invoke-EditorButton "^$mode$"
        Invoke-EditorButton "^$next$" MenuItem
        Wait-EditorButton "^$next$" | Out-Null
        Wait-EditorButton '^\d+ / 3$' | Out-Null
        $mode=$next
    }
    Invoke-EditorButton '^Live$'
    Invoke-EditorButton '^Low RAM$' MenuItem
    Wait-EditorButton '^Low RAM$' | Out-Null
    Wait-PreviewControl 'next page enabled' { (Get-EditorButton '^›$').Enabled } | Out-Null
    Invoke-EditorButton '^›$'
    Wait-PreviewControl 'previous page enabled' { (Get-EditorButton '^‹$').Enabled } | Out-Null
    Invoke-EditorButton '^‹$'
    Write-Host "PASS preview controls"
}
function Test-ReaderButtons([string]$Pdf){
    $inReader=$true
    $hash=(Get-FileHash -LiteralPath $Pdf).Hash
    $app=[PreviewDesktop]::new($editor,('--user-data-dir "'+$test+'\reader" "'+$Pdf+'"'),"$slotDir\app")
    try{
        $h=Wait-PreviewControl 'PDF tab' {
            $handle=$app.Editor('reader.pdf')
            if($handle -ne [IntPtr]::Zero){$handle}
        } 40
        $window=[Windows.Automation.AutomationElement]::FromHandle($h)
        $null=Get-PreviewElements
        $app.Resize(1980,980)
        Wait-PreviewReady
        Wait-EditorButton '^1 / 3$' | Out-Null
        Invoke-EditorButton '^›$'
        Wait-EditorButton '^2 / 3$' | Out-Null
        Invoke-EditorButton '^←$'
        Wait-EditorButton '^1 / 3$' | Out-Null
        Invoke-EditorButton '^→$'
        Wait-EditorButton '^2 / 3$' | Out-Null
        Invoke-EditorButton '^‹$'
        Wait-EditorButton '^1 / 3$' | Out-Null
        Invoke-EditorButton '^\d+%$'
        Wait-EditorButton '^100%$' | Out-Null
        Invoke-EditorButton '^\+$'
        Wait-PreviewControl 'zoom in' { [int](Get-EditorButton '^\d+%$').Name.TrimEnd('%') -gt 100 } | Out-Null
        Invoke-EditorButton '^−$'
        Wait-EditorButton '^100%$' | Out-Null
        Invoke-EditorButton '^Fit page$'
        Invoke-EditorButton '^Fit width$'
        Invoke-EditorButton '^Find$'
        Invoke-EditorButton '^Find next$'
        Invoke-EditorButton '^‹$' Button 1
        Invoke-EditorButton '^Close$'
        Invoke-EditorButton '^\d+ / 3$'
        Invoke-EditorButton '^Go to page$'
        if(Get-EditorButton '^Close$'){Invoke-EditorButton '^Close$'}
        # The sample has no selection or annotations. These must not write.
        foreach($name in 'Highlight','Save annotated copy…','Save notes to PDF…'){
            Invoke-EditorButton "^$name$"
        }
        Invoke-EditorButton '^Reload$'
        Wait-EditorButton '^\d+ / 3$' | Out-Null
        # The page picker needs the complete JSON request over stdin.
        Invoke-EditorButton '^Pages$'
        Close-TestDialog 'reader.pdf'
        Invoke-EditorButton '^Open in separate window$'
        Invoke-EditorButton '^Return to tab$'
        Wait-EditorButton '^Open in separate window$' | Out-Null
        if($hash -ne (Get-FileHash -LiteralPath $Pdf).Hash){throw 'Reader changed the original PDF'}
        Test-EditorLog "$test\reader\logs\Zed.log"
        Write-Host 'PASS PDF reader controls'
    }finally{$app.Dispose()}
}
function Test-EditorLog([string]$Path){
    if(Select-String -LiteralPath $Path -Pattern 'panicked at|while it is already being updated|ERROR \[zed::(typst_preview|pdf_reader|updates)|ERROR \[settings_ui::typst_features' -Quiet){
        throw 'Vez error in Zed.log'
    }
}
function Open-VezSettings {
    $app.Key(118)
    $handle=Wait-PreviewControl 'Settings window' {
        $found=$app.Editor('Settings')
        if($found -ne [IntPtr]::Zero){$found}
    } 20
    $window=[Windows.Automation.AutomationElement]::FromHandle($handle)
    $null=Get-PreviewElements
    $app.Resize(1620,1100)
    Invoke-ButtonClick (Wait-EditorButton '^Configure Vez$')
    return $window
}
function Test-UpdateButtons {
    $inSettings=$true
    $window=Open-VezSettings
    $anchor=Wait-EditorButton '^Choose version…$'
    $scrollX=$anchor.X
    $scrollY=$anchor.Y
    function Invoke-Update([string]$Label,[string]$Expected){
        $file="$install\requests.txt"
        $count=@(Get-Content -LiteralPath $file).Count
        Invoke-EditorButton "^$Label$"
        Wait-PreviewControl "request $Expected" {
            @(Get-Content -LiteralPath $file | Select-Object -Skip $count) -contains $Expected
        } | Out-Null
    }
    function Cancel-Update([string]$Label){
        Invoke-EditorButton "^$Label$"
        $dialog=Wait-PreviewControl "confirmation for $Label" {
            $handle=$app.Popup()
            if($handle -ne [IntPtr]::Zero){$handle}
        }
        if($Label -eq 'Restart to Update'){
            $native=[Windows.Automation.AutomationElement]::FromHandle($dialog)
            $later=Wait-PreviewControl 'Later' {
                $native.FindFirst([Windows.Automation.TreeScope]::Descendants,
                    [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,'Later'))
            }
            $app.ClickPromptButton([IntPtr]$later.Current.NativeWindowHandle)
        }else{$app.CloseDialog($dialog)}
        Wait-PreviewControl "closing $Label" { $app.Popup() -eq [IntPtr]::Zero } | Out-Null
    }
    Invoke-Update 'Check for Updates' '--update'
    Invoke-Update 'Choose version…' '--versions 1'
    Wait-EditorButton '^Test release one$' | Out-Null
    Cancel-Update 'Test release one'
    Invoke-Update 'Next' '--versions 2'
    Wait-EditorButton '^Test release two$' | Out-Null
    Invoke-Update 'Previous' '--versions 1'
    Wait-EditorButton '^Test release one$' | Out-Null
    Invoke-EditorButton '^Choose version…$'
    foreach($label in 'Switch to Vez 0\.0\.1','Replace existing Zed…','Open official Zed by default…','Repair…'){
        Cancel-Update $label
    }
    Invoke-Update 'Create desktop shortcut' '--shortcut'
    Invoke-Update 'Setup: 日本語' '--language'
    # Stage a fictional update in the fixture only. Check that choosing
    # Later doesn't exit the editor or request a handoff.
    $stateFile="$install\state.json"
    $state=Get-Content $stateFile -Raw | ConvertFrom-Json
    $state.current.directory='abcdef0123456789'
    $state | ConvertTo-Json -Depth 5 | Set-Content $stateFile -Encoding utf8NoBOM
    Invoke-Update 'Check for Updates' '--update'
    Cancel-Update 'Restart to Update'
    if(Get-Content "$install\requests.txt" | Where-Object {$_ -notmatch '^--(auto|update|versions [12]|shortcut|language)$'}){
        throw 'Cancelling a prompt triggered an installation change'
    }
    Write-Host 'PASS installation requests'
}
function Test-SettingsButtons {
    $inSettings=$true
    $window=Open-VezSettings
    $manual=Wait-EditorButton '^Manual$'
    $scrollX=$manual.X
    $scrollY=$manual.Y
    $json="$cfg\settings.json"
    $choices=[ordered]@{'Show once'='reveal_once';'Resume following'='resume_follow';'Select word'=$null}
    foreach($name in $choices.Keys){
        Invoke-EditorButton "^$name$"
        Wait-PreviewControl "saving $name" {
            $v=Get-Content -LiteralPath $json -Raw | ConvertFrom-Json
            $v.vez.preview.source_double_click -eq $choices[$name]
        } | Out-Null
    }
    # Select an alternative before restoring the default of each option.
    # Only button groups in the Vez page of the disposable profile qualify.
    $allowed='^(Manual|With title|On save|As you type|Next to source|Project target folder|Save only|Open in Vez|Default app|Ask|typstyle|typstfmt|Off|On|80|100|120|160|2|4|8|None|Fill|Sentence|step|stepless|paged|html|bundle|singleFile|lockDatabase|auto|onPowerSaving)$'
    $buttons=@(Get-PreviewElements | Where-Object {$_.Type -eq 'ControlType.Button' -and $_.Name})
    $unknown=@($buttons.Name | Where-Object {
        $_ -notmatch $allowed -and $_ -notmatch '^(Expand|Collapse|Edit settings\.json|\./|Select word|Show once|Resume following)$'
    })
    if($unknown){throw "Unclassified settings buttons: $($unknown -join ', ')"}
    $rows=@($buttons | Where-Object {$_.Name -match $allowed} | Sort-Object Y,X)
    $groups=($rows | Group-Object Y).Count
    if($groups -lt 24){throw "Missing settings groups, found $groups"}
    $indices=@{}
    $targets=foreach($button in $rows){
        $name=$button.Name
        [pscustomobject]@{Name=$name;Index=[int]$indices[$name]}
        $indices[$name]++
    }
    [array]::Reverse($targets)
    foreach($target in $targets){
        Invoke-EditorButton ('^'+[regex]::Escape($target.Name)+'$') Button $target.Index
    }
    Invoke-EditorButton '^Manual$'
    Invoke-EditorButton '^With title$'
    Wait-PreviewControl 'export trigger JSON' {
        (Get-Content -LiteralPath $json -Raw | ConvertFrom-Json).lsp.tinymist.settings.exportPdf -eq 'onDocumentHasTitle'
    } | Out-Null
    Invoke-EditorButton '^\./$'
    Close-TestDialog 'Relative folder (e.g. figures/images, blank for root)'
    Invoke-EditorButton '^Edit settings\.json$'
    Wait-PreviewControl 'open settings.json' { $app.Titles() -match 'settings\.json' } | Out-Null
    Write-Host "PASS Vez settings ($groups button groups and source double-click)"
}
