# SPDX-License-Identifier: GPL-3.0-or-later
# Select a visible control in the test application's UI Automation tree.
# Re-read bounds after each action because most controls are rebuilt.
function Get-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $buttons=@(Get-PreviewElements | Where-Object {
        $_.Type -eq "ControlType.$Type" -and $_.Name -match $Label
    } | Sort-Object Y,X)
    if($Index -lt $buttons.Count){$buttons[$Index]}
}
function Expand-PreviewPane {
    # A background split can be cached and absent from the accessibility
    # tree. Focus and expand it without clicking a link in the document.
    $app.Key(116) # F5, workspace::ActivatePaneRight
    Start-Sleep -Milliseconds 150
    $app.Key(115) # F4, workspace::ZoomIn (idempotent, not a toggle)
    Start-Sleep -Milliseconds 200
}
function Restore-PreviewPane {
    Expand-PreviewPane
    $layout.Shrink=!$layout.Shrink
    # Keep the width stable so refreshing the pane cannot change zoom.
    $app.Resize($layout.Width,($layout.Height-12*[int]$layout.Shrink))
}
function Get-SettingsScroll([int]$Y,[int]$Height,[int]$Top,[int]$Bottom){
    if($Y -lt $Top){return -1}
    if($Y -gt $Bottom-$Height){return 1}
    return 0
}
function Get-PreviewLayout([string[]]$Buttons){
    # Only classify complete toolbars. A cached pane can be absent for
    # a frame. Never infer a compact layout from one missing button.
    if('Live' -notin $Buttons -or 'Tools' -notin $Buttons -or !($Buttons -match '^\d+%$')){return}
    if('Save PDF' -in $Buttons -and 'Zoom in' -in $Buttons -and 'Zoom out' -in $Buttons){return 'wide'}
    if('Save PDF' -notin $Buttons -and 'Zoom in' -notin $Buttons -and 'Zoom out' -notin $Buttons){return 'compact'}
}
function Invoke-PreviewAction([string]$Placement,[string]$Name){
    if($Placement -eq 'wide'){Invoke-EditorButton ('^'+$Name+'$')}
    elseif($Placement -ne 'compact'){throw "Unknown toolbar: $Placement"}
    elseif($Name -eq 'Save PDF'){Invoke-ToolsEntry $Name}
    else{Test-Zoom $Name}
}
function Wait-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $retry=[Diagnostics.Stopwatch]::StartNew()
    Wait-PreviewControl "$Type $Label" {
        $item=Get-EditorButton $Label $Type $Index
        if($item){return $item}
        if($layout -and !$inSettings -and $retry.ElapsedMilliseconds -gt 900 -and
            $Type -eq 'Button' -and !(Get-EditorButton '^(Tools|Close|Configure Vez)$')){
            Restore-PreviewPane
            $retry.Restart()
        }
    }
}
function Invoke-EditorButton([string]$Label,[string]$Type='Button',[int]$Index=0){
    $button=Wait-EditorButton $Label $Type $Index
    if($inSettings){
        $bottom=$app.ScreenBottom()
        for($i=0;;$i++){
            $direction=Get-SettingsScroll $button.Y $button.Height $scrollTop $bottom
            if(!$direction){break}
            if($i -ge 120){
                throw "Could not scroll to $Label at y=$($button.Y), viewport=$scrollTop..$bottom"
            }
            $app.Scroll($scrollX,$scrollY,$direction)
            Start-Sleep -Milliseconds 120
            $button=Wait-EditorButton $Label $Type $Index
        }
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
    if($Source){
        # Wait for the split before zooming, or we could zoom the editor.
        # On a small desktop neither pane may expose its controls yet.
        Wait-PreviewControl 'preview split' {
            if(Get-EditorButton '^Live$'){return $true}
            if((Test-Path -LiteralPath $log) -and
                (Select-String -LiteralPath $log -SimpleMatch 'Typst preview tracking editor' -Quiet)){return $true}
            if($focus.ElapsedMilliseconds -gt 3000){
                $app.Key(119)
                $focus.Restart()
            }
        } 40 | Out-Null
        Expand-PreviewPane
        $focus.Restart()
    }
    Wait-PreviewControl 'three-page document' {
        $ready=Get-EditorButton '^\d+ / 3$'
        if($ready){return $ready}
        if($Source -and $focus.ElapsedMilliseconds -gt 3000){
            if(Get-EditorButton '^Retry$'){
                Invoke-EditorButton '^Retry$'
            }elseif(!(Get-EditorButton '^Live$')){
                Restore-PreviewPane
            }
            $focus.Restart()
        }
    } 50 | Out-Null
}
function Test-NativeWriting {
    $known=$app.EditorWindows()
    $app.Resize(1060,790)
    $app.Key(114) # Select just the formula.
    $app.Key(115)
    Wait-EditorButton '^Replace selection$' | Out-Null
    Invoke-EditorButton '^Cancel$'
    if((Get-FileHash -LiteralPath $paper).Hash -ne $before){throw 'Cancel changed the file'}
    $app.Key(115)
    Invoke-EditorButton '^Replace selection$'
    $app.Key(116)
    Wait-PreviewControl 'saved formula' {
        ([string](Read-PreviewFixture $paper)).TrimEnd() -eq '$frac(a, b)$'
    } | Out-Null
    Start-Sleep -Milliseconds 350
    $app.Key(117)
    Start-Sleep -Milliseconds 250
    $app.Key(116)
    Wait-PreviewControl 'undo formula in one transaction' {
        ([string](Read-PreviewFixture $paper)).TrimEnd() -eq '\frac{a}{b}'
    } | Out-Null
    $app.Key(114)
    $app.Key(118)
    $row=Wait-PreviewControl 'review picker' {
        Get-PreviewElements | Where-Object Name -match '^Suggest a replacement' | Select-Object -First 1
    }
    $app.Click($row.X,$row.Y)
    Wait-EditorButton '^Save$' | Out-Null
    Invoke-EditorButton '^Save$'
    $path=$paper+'.vez-review.json'
    Wait-PreviewControl 'comment file' { Test-Path -LiteralPath $path } | Out-Null
    $saved=Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
    if($saved[0].quote.TrimEnd() -ne '\frac{a}{b}' -or $saved[0].replacement -cne $saved[0].quote){throw 'Invalid suggestion'}
    foreach($case in @(@(119,'^en_US$'),@(120,'^ZIP of selected files$'))){
        $app.Key($case[0])
        Wait-PreviewControl ('writing command '+$case[1]) {
            Get-PreviewElements | Where-Object Name -match $case[1] | Select-Object -First 1
        } | Out-Null
        $app.Key(27)
        Wait-PreviewControl 'dismiss picker' {!(Get-PreviewElements | Where-Object Name -match $case[1])} | Out-Null
    }
    if(@($app.EditorWindows() | Where-Object {$_ -notin $known}).Count){throw 'Unexpected writing window'}
    Write-Host 'PASS native formula, Cancel, one-step undo, review, spelling and export with no helper'
}
function Test-ManuscriptCheck {
    # Dedicated test bindings, with the source still focused before F8.
    $app.Key(117) # F6, remove the escape before #include without saving.
    $app.Key(119) # F8, vez::CheckManuscript
    $summary='Compilation failed.+Diagnostics 1\b.+Citations 0\b.+Headings 1\b.+Details'
    $diagnostic=Wait-PreviewControl 'manuscript report and chapter error' {
        $items=@(Get-PreviewElements)
        if(!($items | Where-Object { $_.Name -match $summary })){return}
        # The emoji occupies one Unicode scalar but two UTF-16 code units.
        $items | Where-Object { $_.Name -match 'Error.+chapter\.typ:2:7\b.+missingVezCheck' } |
            Select-Object -First 1
    } 45
    $app.Click($diagnostic.X,$diagnostic.Y)
    Wait-PreviewControl 'diagnostic opens chapter.typ in this editor' {
        $app.Titles().Contains('chapter.typ') -and
            $app.Editor('chapter.typ') -eq $h -and
            !(Get-PreviewElements | Where-Object { $_.Name -match $summary })
    } 20 | Out-Null
}
function Test-ReportPopovers {
    # Exercise the commands from the focused preview on a private desktop.
    $known=$app.EditorWindows()
    foreach($key in 114,113,112){
        $app.Key($key)
        if($key -eq 112){
            Invoke-EditorButton '^Stop recording$'
        }
        $button=Wait-PreviewControl 'report inside editor' {Get-EditorButton '^Copy all$'} 95
        if(@($app.EditorWindows() | Where-Object {$_ -notin $known}).Count){throw 'Unexpected report window'}
        if($key -eq 114){
            # Allow the 150 ms entrance to finish before checking its position.
            Start-Sleep -Milliseconds 250
            $button=Wait-EditorButton '^Copy all$'
            $bounds=$window.Current.BoundingRectangle
            if($button.Y -lt ($bounds.Top + 0.45*$bounds.Height)){throw 'Expected summary at bottom'}
            $app.Key(27)
        }else{
            Invoke-EditorButton '^Close$'
        }
        Wait-PreviewControl 'return from report' {!(Get-EditorButton '^Copy all$')} | Out-Null
    }
    Write-Host 'PASS summary, document profile and server recording inside editor'
}
function Test-PreviewButtons {
    Wait-EditorButton '^\d+ / 3$' | Out-Null
    $retry=[Diagnostics.Stopwatch]::StartNew()
    $placement=Wait-PreviewControl 'Live toolbar' {
        $buttons=@(Get-PreviewElements | Where-Object Type -eq 'ControlType.Button')
        $value=Get-PreviewLayout $buttons.Name
        if($value){return $value}
        if($retry.ElapsedMilliseconds -gt 900){
            Restore-PreviewPane
            $retry.Restart()
        }
    }
    Write-Host "Live toolbar: $placement"
    Invoke-PreviewAction $placement 'Save PDF'
    $picker=Wait-PreviewControl 'PDF picker' {
        $dialog=$app.Popup()
        if($dialog -ne [IntPtr]::Zero){$dialog}
    }
    $app.CloseDialog($picker)
    Wait-PreviewControl 'closed picker' { $app.Popup() -eq [IntPtr]::Zero } | Out-Null
    if(Test-Path -LiteralPath "$test\paper\main.pdf"){throw 'PDF exported despite cancellation'}
    Test-Zoom 'Fit page'
    Test-Zoom '100%'
    Invoke-PreviewAction $placement 'Zoom in'
    Wait-EditorButton '^1[12]\d%$' | Out-Null
    Invoke-PreviewAction $placement 'Zoom out'
    Wait-EditorButton '^100%$' | Out-Null
    Invoke-EditorButton '^Find \(Ctrl\+F\)$'
    Wait-EditorButton '^Find next$' | Out-Null
    Invoke-EditorButton '^Close$'
    $follow=Wait-EditorButton '^(Pause following|Return to cursor and resume following)$'
    Invoke-ButtonClick $follow
    $other=if($follow.Name -eq 'Pause following'){'Return to cursor and resume following'}else{'Pause following'}
    Invoke-EditorButton "^$other$"
    Wait-EditorButton ('^'+$follow.Name+'$') | Out-Null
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
    Invoke-EditorButton '^Next slide$'
    Wait-EditorButton '^2 / 3$' | Out-Null
    Invoke-EditorButton '^Previous slide$'
    Wait-EditorButton '^1 / 3$' | Out-Null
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
        # The page navigator runs inside the current PDF pane.
        Invoke-EditorButton '^Pages$'
        Invoke-EditorButton '^Go to page$' MenuItem
        Wait-EditorButton '^Close$' | Out-Null
        Invoke-EditorButton '^Close$'
        Invoke-EditorButton '^Pages$'
        Invoke-EditorButton '^Thumbnails and bookmarks…$' MenuItem
        Wait-EditorButton '^Page 3$' | Out-Null
        Invoke-EditorButton '^Page 2$'
        Wait-EditorButton '^2 / 3$' | Out-Null
        Invoke-EditorButton '^Pages$'
        Invoke-EditorButton '^Thumbnails and bookmarks…$' MenuItem
        Invoke-EditorButton '^Close$'
        Wait-EditorButton '^2 / 3$' | Out-Null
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
    $first=Wait-EditorButton '^Edit settings\.json$'
    $scrollTop=$first.Y-[int]($first.Height/2)
    $scrollX=$first.X
    $scrollY=$first.Y+80
    function Invoke-Update([string]$Label,[string]$Expected){
        $file="$install\requests.txt"
        # The helper records a request before the editor has re-enabled
        # controls and removed its status line. Wait for two matching UIA
        # snapshots, then click once. Never retry a potentially mutating action.
        $sample=@{Bounds=$null}
        Wait-PreviewControl "stable $Label" {
            $item=Get-EditorButton "^$Label$"
            if(!$item -or !$item.Enabled){$sample.Bounds=$null;return}
            $bounds="$($item.X) $($item.Y) $($item.Width) $($item.Height)"
            if($sample.Bounds -eq $bounds){return $true}
            $sample.Bounds=$bounds
        } | Out-Null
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
    Invoke-Update 'Check for Updates' '--probe'
    Invoke-Update 'Choose version' '--versions 1'
    Wait-EditorButton '^Test release one$' | Out-Null
    Cancel-Update 'Test release one'
    Invoke-Update 'Next' '--versions 2'
    Wait-EditorButton '^Test release two$' | Out-Null
    Invoke-Update 'Previous' '--versions 1'
    Wait-EditorButton '^Test release one$' | Out-Null
    Invoke-EditorButton '^Choose version$'
    foreach($label in 'Switch to Vez 0\.0\.1','Replace existing Zed','Open official Zed by default','Repair'){
        Cancel-Update $label
    }
    Invoke-Update 'Create desktop shortcut' '--shortcut'
    Invoke-Update 'Setup: 日本語' '--language'
    # A pending restart must not hide a newer release. The recording helper
    # never installs anything, so supply each result just before its request.
    $stateFile="$install\state.json"
    $state=Get-Content $stateFile -Raw | ConvertFrom-Json -AsHashtable
    $state.current.directory='abcdef0123456789'
    $state.availableTag='newer'
    $state.availableLabel='Test release'
    $state | ConvertTo-Json -Depth 5 | Set-Content $stateFile -Encoding utf8NoBOM
    Invoke-Update 'Check for Updates' '--probe'
    Wait-EditorButton '^Download Update$' | Out-Null
    $state.current.tag=$state.availableTag
    $state.availableTag=$null
    $state.availableLabel=$null
    $state | ConvertTo-Json -Depth 5 | Set-Content $stateFile -Encoding utf8NoBOM
    Invoke-Update 'Download Update' '--update'
    Cancel-Update 'Restart to Update'
    if(Get-Content "$install\requests.txt" | Where-Object {$_ -notmatch '^--(auto|probe|update|versions [12]|shortcut|language)$'}){
        throw 'Cancelling a prompt triggered an installation change'
    }
    Write-Host 'PASS installation requests'
}
function Get-NewEditorWindow([IntPtr[]]$Known,[IntPtr[]]$Visible){
    $added=@($Visible | Where-Object {$_ -notin $Known -and $_ -ne [IntPtr]::Zero})
    if($added.Count -eq 1){return $added[0]}
}
function Test-SettingsButtons {
    $inSettings=$true
    $window=Open-VezSettings
    $first=Wait-EditorButton '^Edit settings\.json$'
    $scrollTop=$first.Y-[int]($first.Height/2)
    $scrollX=$first.X
    $scrollY=$first.Y+80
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
    $allowed='^(Keep text|Cite in text|References only|IEEE|APA|Chicago|MLA|Manual|With title|On save|As you type|Next to source|Project target folder|Save only|Open in Vez|Default app|Ask|typstyle|typstfmt|Off|On|80|100|120|160|2|4|8|None|Fill|Sentence|In stages|All at once|Pages|HTML|Bundle|Single file|Project database|Automatic|On battery saver)$'
    $buttons=@(Get-PreviewElements | Where-Object {$_.Type -eq 'ControlType.Button' -and $_.Name})
    $unknown=@($buttons.Name | Where-Object {
        $_ -notmatch $allowed -and $_ -notmatch '^(Expand|Collapse|Edit settings\.json|Same folder|Select word|Show once|Resume following)$'
    })
    if($unknown){throw "Unclassified settings buttons: $($unknown -join ', ')"}
    $rows=@($buttons | Where-Object {$_.Name -match $allowed} | Sort-Object Y,X)
    $groups=($rows | Group-Object Y).Count
    if($groups -lt 26){throw "Missing settings groups, found $groups"}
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
    $settingsWindow=$window
    $settingsHandle=[IntPtr]$window.Current.NativeWindowHandle
    $known=$app.EditorWindows()
    Invoke-EditorButton '^Same folder$'
    $popup=Wait-PreviewControl 'folder input' {Get-NewEditorWindow $known $app.EditorWindows()}
    try{
        $app.UseEditorWindow($popup)
        $window=[Windows.Automation.AutomationElement]::FromHandle($popup)
        Wait-EditorButton '^OK$' | Out-Null
        Invoke-ButtonClick (Wait-EditorButton '^Cancel$')
        Wait-PreviewControl 'closing folder input' {$popup -notin $app.EditorWindows()} | Out-Null
    }finally{
        $app.UseEditorWindow($settingsHandle)
        $window=$settingsWindow
    }
    $app.CheckAlive('folder input')
    Wait-EditorButton '^Same folder$' | Out-Null
    Invoke-EditorButton '^Edit settings\.json$'
    Wait-PreviewControl 'open settings.json' { $app.Titles() -match 'settings\.json' } | Out-Null
    Write-Host "PASS Vez settings ($groups button groups and source double-click)"
}
