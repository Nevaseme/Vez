# SPDX-License-Identifier: GPL-3.0-or-later
# Exercise the packaged editor on a private desktop. Run as a separate pwsh
# process so test-only environment variables never reach other commands.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Slot,
    [string[]]$Only,
    [string]$Cli,
    [string]$RuntimeZip,
    [ValidateRange(900,4096)][int]$PreviewWidth=2200,
    [ValidateRange(760,4096)][int]$PreviewHeight=1050
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/Scratch.ps1"
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/PreviewDesktop.cs"
. "$PSScriptRoot/EditorButtons.ps1"
$slotDir=(Resolve-Path -LiteralPath $Slot).Path
$editor="$slotDir\app\Zed.exe"
$server="$slotDir\runtime\tinymist.exe"
$evidence=$Only -contains 'Evidence'
if($evidence){. "$PSScriptRoot/Manuscript.ps1"}
$manuscript=$evidence -or $Only -contains 'Manuscript'
if($manuscript -and $Only.Count -ne 1){throw 'Run the manuscript fixture separately'}
$calculation=$Only -contains 'Calculation'
$research=$calculation -or $Only -contains 'Research'
if($research -and $Only.Count -ne 1){throw 'Run the research fixture separately'}
. "$PSScriptRoot/Research.ps1"
$writing=$Only -contains 'Writing'
if($writing -and $Only.Count -ne 1){throw 'Run the native writing fixture separately'}
$liveCache=$Only -contains 'LiveCache'
if($liveCache){
    if($Only.Count -ne 1){throw 'Run the Live cache fixture separately'}
    . "$PSScriptRoot/LiveCache.ps1"
}
$cover=$Only -contains 'Cover'
if($cover -and $Only.Count -ne 1){throw 'Run the cover fixture separately'}
$required=@($editor,$server)

foreach($path in $required){
    if(!(Test-Path -LiteralPath $path -PathType Leaf)){throw "Missing $path"}
}
function Read-PreviewFixture([string]$Path) {
    # Allow the editor to replace or write the file while a save is observed.
    $share=[IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
    try {
        $stream=[IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,$share)
        try {
            $reader=[IO.StreamReader]::new($stream)
            try {return $reader.ReadToEnd()} finally {$reader.Dispose()}
        }finally{$stream.Dispose()}
    }catch [IO.IOException]{return $null}
}
function Wait-PreviewControl([string]$Step,[scriptblock]$Probe,[int]$Seconds=12){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        $app.CheckAlive($Step)
        $found=& $Probe
        if($found){return $found}
        Start-Sleep -Milliseconds 150
    }while($timer.Elapsed.TotalSeconds -lt $Seconds)
    if($window){
        $labels=@(Get-PreviewElements | Where-Object {$_.Type -eq 'ControlType.MenuItem' -or $_.Type -eq 'ControlType.Button'} | ForEach-Object {$_.Name} | Where-Object { $_ })
        Write-Host ("Client: "+($app.ClientSize() -join 'x')+"; controls: "+($labels -join ", "))
    }
    if($log -and (Test-Path -LiteralPath $log)){
        Select-String -LiteralPath $log -Pattern 'tinymist|typst_preview|panic|failed to load extension|ERROR|CRITICAL' |
            Select-Object -Last 8 | ForEach-Object {Write-Host $_.Line}
    }
    throw "Timed out waiting for $Step. Windows: $($app.Titles())"
}
function Test-CoverCursor {
    # Keep focus in the source split. The ring is painted on a canvas and
    # has no UI Automation node, so inspect its page and point in the log.
    Wait-PreviewControl 'Tinymist startup' {
        (Test-Path -LiteralPath $log) -and
            (Select-String -LiteralPath $log -SimpleMatch 'tinymist/compileStatus' -Quiet)
    } 40 | Out-Null
    $app.Key(119) # F8
    Wait-PreviewControl 'initial Live cover' {
        (Test-Path -LiteralPath $log) -and
            (Select-String -LiteralPath $log -Pattern 'Live paint rev=\d+ page=1 ' -Quiet)
    } 50 | Out-Null
    foreach($target in @(
        @{text='#cover('; x=110; y=78}
        @{text='日本語の表題'; x=132; y=78}
        @{text='2031", "04", "05'; x=130; y=137}
        @{text='2031", "04", "17'; x=130; y=177}
        @{text='"7"'; x=116; y=198}
        @{text='試験用紙'; x=132; y=228}
        @{text='別のタイトル'; x=276; y=296}
        @{text='直接入力した見出し'; x=253; y=336}
    )){
        $line=Select-String -LiteralPath $paper -SimpleMatch $target.text
        $body='Live cursor ring page 3 '
        $count=@(Select-String -LiteralPath $log -SimpleMatch $body).Count
        $app.Key(123) # F12, end of body
        Wait-PreviewControl 'cursor ring on page three' {
            @(Select-String -LiteralPath $log -SimpleMatch $body).Count -gt $count
        } | Out-Null
        $ring='Live cursor ring page 1 at (\d+\.\d+),(\d+\.\d+)'
        $count=@(Select-String -LiteralPath $log -Pattern $ring).Count
        $app.Key(122) # F11, beginning of document
        for($i=1;$i -lt $line.LineNumber;$i++){$app.Key(40)}
        # Move two characters from the start of the matched source fragment.
        for($i=0;$i -lt $line.Line.IndexOf($target.text)+2;$i++){$app.Key(39)}
        Wait-PreviewControl "cover ring at $($target.text)" {
            $hits=@(Select-String -LiteralPath $log -Pattern $ring)
            if($hits.Count -le $count){return}
            $point=$hits[-1].Matches[0].Groups
            [Math]::Abs([double]$point[1].Value-$target.x) -lt 8 -and
                [Math]::Abs([double]$point[2].Value-$target.y) -lt 8
        } | Out-Null
        Write-Host "PASS body to cover ring at $($target.text)"
    }
}
function Get-PreviewElements {
    $nodes=$window.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
    foreach($node in $nodes){
        try{$e=$node.Current;$r=$e.BoundingRectangle}
        catch [Windows.Automation.ElementNotAvailableException]{continue}
        if(!$r.IsEmpty -and $r.Width -gt 0 -and $r.Height -gt 0){
            [pscustomobject]@{Enabled=$e.IsEnabled;Type=$e.ControlType.ProgrammaticName;Name=$e.Name;Height=[int]$r.Height;X=[int]($r.X+$r.Width/2);Y=[int]($r.Y+$r.Height/2)}
        }
    }
}
function Get-PreviewMenuEntry([string]$Name){
    $state=@{clicked=$false;timer=[Diagnostics.Stopwatch]::StartNew()}
    Wait-PreviewControl "preview menu > $Name" {
        $items=@(Get-PreviewElements)
        $menu=@($items | Where-Object Type -eq 'ControlType.MenuItem')
        if($menu.Count){
            $menu | Where-Object Name -eq $Name | Select-Object -First 1
            return
        }
        $tools=$items | Where-Object {$_.Type -eq 'ControlType.Button' -and $_.Name -eq 'Tools'} | Select-Object -First 1
        if(!$tools){
            if($state.timer.ElapsedMilliseconds -gt 850){
                Restore-PreviewPane
                $state.timer.Restart()
            }
            return
        }
        if(!$state.clicked -or $state.timer.ElapsedMilliseconds -gt 850){
            $app.Click($tools.X,$tools.Y)
            $state.clicked=$true
            $state.timer.Restart()
        }
    } 20
}
function Test-ImageOptimizer {
    $image=Join-Path (Split-Path $paper) 'sample.png'
    $bitmap=[Drawing.Bitmap]::new(64,32)
    try {
        $bitmap.SetPixel(1,1,[Drawing.Color]::Blue)
        $bitmap.Save($image,[Drawing.Imaging.ImageFormat]::Png)
    }finally{$bitmap.Dispose()}
    $hash=(Get-FileHash -LiteralPath $image).Hash
    Invoke-ToolRow '^Optimize a copy…$'
    Wait-PreviewControl 'select a PNG' {$app.ChooseReport($image)} | Out-Null
    Wait-ToolRow '^Width\s+64 × 32 px$' | Out-Null
    Invoke-ToolRow '^PNG → JPEG'
    Wait-ToolRow '^JPEG quality\s+85$' | Out-Null
    Invoke-ToolRow '^JPEG → PNG$'
    Wait-ToolRow '^Insert copy\s+\d+ B → \d+ B$' | Out-Null
    $app.Key(27)
    Wait-PreviewControl 'close image optimizer' {
        !(Get-PreviewElements | Where-Object Name -match '^Insert copy')
    } | Out-Null
    if((Get-FileHash -LiteralPath $image).Hash -ne $hash){throw 'Image optimization changed the original'}
}
Invoke-VezFixture desktop {
    param($test)
    if($Only -contains 'Session'){
        # The installer tests the helper's command line separately. Exercise
        # the real editor with startup restoration off and a dirty buffer.
        $env:ZED_TYPST_MANAGED=$null
        $env:ZED_STATELESS=$null
        $env:LOCALAPPDATA="$test\local"
        $env:APPDATA="$test\roaming"
        New-Item -ItemType Directory -Path $env:LOCALAPPDATA,$env:APPDATA | Out-Null
        foreach($kind in 'folder','standalone'){
            $data="$test\$kind"
            New-Item -ItemType Directory -Path "$data\config","$data\paper" | Out-Null
            $src="$data\paper\session-check.txt"
            [IO.File]::WriteAllText($src,'XYZ')
            @{telemetry=@{diagnostics=$false;metrics=$false};disable_ai=$true;auto_update=$false
              ensure_final_newline_on_save=$false;auto_install_extensions=@{html=$false};suggest_extensions=$false
              restore_on_startup="none";session=@{trust_all_worktrees=$true;restore_unsaved_buffers=$true}
            } | ConvertTo-Json -Depth 6 | Set-Content "$data\config\settings.json" -Encoding utf8NoBOM
            '[{"bindings":{"f6":"workspace::Save","f8":"editor::Delete","f9":"zed::Quit"}}]' |
                Set-Content "$data\config\keymap.json" -Encoding utf8NoBOM
            $log="$data\logs\Zed.log"
            $opts='--user-data-dir "'+$data+'"'
            $open=if($kind -eq 'folder'){'"'+$data+'\paper" "'+$src+'"'}else{'"'+$src+'"'}
            foreach($round in 1,2){
                $arguments=if($round -eq 1){$opts+' '+$open}else{$opts+' --vez-restore-session'}
                $app=[PreviewDesktop]::new($editor,$arguments,"$slotDir\app")
                try{
                    Wait-PreviewControl "$kind session (launch $round)" {
                        $app.Editor('session-check.txt') -ne [IntPtr]::Zero
                    } 40 | Out-Null
                    Start-Sleep -Milliseconds 1200
                    if($round -eq 1){
                        $app.Key(119) # Delete X, leaving YZ unsaved.
                        Start-Sleep -Milliseconds 1300
                    }else{
                        $app.Key(117) # Save the restored buffer.
                        Wait-PreviewControl 'saving restored contents' { (Read-PreviewFixture $src) -ceq 'YZ' } | Out-Null
                    }
                    $app.Key(120) # Quit via the normal workspace shutdown path.
                    if(!$app.WaitForExit(20000)){throw "Could not quit after $kind launch $round"}
                    if($round -eq 1 -and [IO.File]::ReadAllText($src) -cne 'XYZ'){throw 'Expected an unsaved edit'}
                }finally{$app.Dispose()}
            }
            Write-Host "PASS restored $kind session with unsaved edits"
        }
        return
    }
    $cfg="$test\data\config"
    New-Item -ItemType Directory -Path $cfg,"$test\data\extensions\installed","$test\paper" | Out-Null
    Copy-Item -LiteralPath "$slotDir\runtime\typst" -Destination "$test\data\extensions\installed" -Recurse
    Copy-Item -LiteralPath "$slotDir\typst-index.inc" -Destination "$test\data\extensions\index.json"
    [IO.File]::SetLastWriteTimeUtc("$test\data\extensions\index.json",[datetime]::UtcNow)
    $env:ZED_EXPERIMENTAL_A11Y='1'
    $env:ZED_TYPST_MANAGED=$null
    $env:ZED_STATELESS=$null
    $env:LOCALAPPDATA="$test\local"
    $env:ZED_LOG='info,zed::typst_preview=debug'
    if($evidence){$env:ZED_LOG='info,zed::typst_preview::live_preview=trace,zed::typst_preview::live_preview::native_pdf=trace'}
    @{telemetry=@{diagnostics=$false;metrics=$false};disable_ai=$true;auto_update=$false;auto_install_extensions=@{html=$false};suggest_extensions=$false
      session=@{trust_all_worktrees=$true;restore_unsaved_buffers=$false}
      lsp=@{tinymist=@{binary=@{path=$server;arguments=@('lsp')}}}
    } | ConvertTo-Json -Depth 12 | Set-Content "$cfg\settings.json" -Encoding utf8NoBOM
    $paper="$test\paper\main.typ"
    if(!$manuscript){
        '[{"bindings":{"f8":"typst::OpenPreviewToTheSide","f7":"zed::OpenSettings","f6":"vez::Chemistry","f5":"workspace::ActivatePaneRight","f4":"workspace::ZoomIn","f3":"vez::DocumentSummary","f2":"vez::ProfileDocument","f1":"vez::ProfileServer","f11":"editor::MoveToBeginning","f12":"editor::MoveToEnd"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
    }
    if($liveCache){
        $env:ZED_LOG='info,zed::typst_preview=debug,zed::typst_preview::live_preview=trace'
        New-LiveCachePaper
    }elseif($cover){
        $env:ZED_LOG='info,zed::typst_preview=debug,zed::typst_preview::live_preview=trace'
        @'
#let cover(title, start, finish, fields: (:)) = {
  set text(kerning: false)
  let put(x, y, value) = place(top + left, dx: x, dy: y, text(str(value)))
  put(80pt, 40pt, title)
  for (row, date) in (start, finish).enumerate() {
    for (col, part) in date.enumerate() {
      let x = 80pt + col * 60pt
      let y = 100pt + row * 40pt
      place(top + left, dx: x, dy: y, block(width: 40pt, align(center, text(str(part)))))
      put(x + 40pt, y, ("年", "月", "日").at(col))
    }
  }
  put(80pt, 160pt, fields.code)
  put(80pt, 190pt, fields.topic)
}
'@ | Set-Content -LiteralPath "$test\paper\template.typ" -Encoding utf8NoBOM
        @'
#import "template.typ": cover
#set page(margin: 30pt)
#cover(
  "日本語の表題",
  ("2031", "04", "05"),
  ("2031", "04", "17"),
  fields: (code: "7", topic: "試験用紙"),
)
#v(250pt)
#align(center)[#text(size: 22pt, "別のタイトル")]
#align(center)[#text(size: 18pt)[直接入力した見出し]]
#pagebreak()
Second page
#pagebreak()
Final results
'@ | Set-Content -LiteralPath $paper -NoNewline -Encoding utf8NoBOM
    }elseif($research){
        New-ResearchPaper
    }elseif($writing){
        '[{"bindings":{"f3":"editor::SelectAll","f4":"vez::ConvertLatexMath","f5":"workspace::Save","f6":"editor::Undo","f7":"vez::Review","f8":"vez::SpellCheck","f9":"vez::ExportDocument"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
        [IO.File]::WriteAllText($paper,'\frac{a}{b}'+[char]10)
    }elseif($evidence){
        $reportPath="$test\before.json"
        New-EvidencePaper
    }elseif($manuscript){
        '[{"bindings":{"f6":"editor::Delete","f8":"vez::CheckManuscript"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
        # The saved source is valid. Removing just the escape in the editor
        # makes the broken chapter reachable only in the unsaved snapshot.
        [IO.File]::WriteAllText($paper,'\#include "chapter.typ"')
        $chapter="$test\paper\chapter.typ"
        [IO.File]::WriteAllText($chapter,"= Chapter`n日本語🧪 #missingVezCheck`n")
        $chapterBefore=(Get-FileHash -LiteralPath $chapter).Hash
    }else{
        # Edit table requires a literal table or an empty line at the caret.
        # Put a spreadsheet-style table at the editor's initial offset.
        $table=if(!$Only -or $Only -contains 'Tools' -or $Only -contains 'Edit table…'){
            "#table(`n  columns: 2,`n  [#text(`"A`")], [#text(`"B`")],`n)`n`n"
        }else{''}
        [IO.File]::WriteAllText($paper,$table+"= Paper`n`nA short paragraph.`n`n#pagebreak()`n= Results`nSecond page.`n#pagebreak()`n= Notes`nFinal page.")
    }
    $allTests=!$Only
    $settings=$allTests -or $Only -contains 'Settings'
    $preview=$allTests -or $Only -contains 'Preview'
    if($allTests -or $Only -contains 'Reader'){
        $pdf="$test\paper\reader.pdf"
        & $server compile --root "$test\paper" $paper $pdf
        if($LASTEXITCODE){throw 'Cannot create test PDF'}
        New-Item -ItemType Directory -Path "$test\reader\config" | Out-Null
        Copy-Item -LiteralPath "$cfg\settings.json" -Destination "$test\reader\config"
        Test-ReaderButtons $pdf
        if(!$allTests -and $Only.Count -eq 1){return}
    }
    $updates=$Only -contains 'Updates'
    if($updates){
        if($Only.Count -ne 1){throw 'Run the installation fixture separately'}
        $install="$test\local\ZedTypst"
        $appPath="$install\versions\0123456789abcdef\app"
        New-Item -ItemType Directory -Path $appPath | Out-Null
        # Never target a real installation. Use only the editor binary and
        # read-only dependencies, with a recording helper in an empty root.
        foreach($file in 'Zed.exe','pdfium.dll','conpty.dll'){
            $original="$slotDir\app\$file"
            if(!(Test-Path -LiteralPath $original)){continue}
            if([IO.Path]::GetPathRoot($original) -eq [IO.Path]::GetPathRoot($appPath)){
                New-Item -ItemType HardLink -Path "$appPath\$file" -Target $original | Out-Null
            }else{ Copy-Item -LiteralPath $original -Destination $appPath }
        }
        $editor="$appPath\Zed.exe"
        $compiler="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
        & $compiler /nologo /platform:x64 "/out:$install\Zed-Typst-Manager.exe" "$PSScriptRoot\UpdateProbe.cs"
        if($LASTEXITCODE){throw 'Cannot build update probe'}
        New-Item -ItemType File -Path "$install\test-installation","$install\requests.txt" | Out-Null
        '{"auto":true,"tabs":true,"current":{"directory":"0123456789abcdef","tag":"current","managerVersion":"0.1.0"},"previous":{"tag":"old","managerVersion":"3.0.0.1"}}' | Set-Content "$install\state.json" -Encoding utf8NoBOM
        $env:ZED_TYPST_MANAGED='1'
    }
    $before=(Get-FileHash -LiteralPath $paper).Hash
    $log="$test\data\logs\Zed.log"
    $arguments='--user-data-dir "'+$test+'\data" "'+$paper+'"'
    if($evidence){$arguments='--user-data-dir "'+$test+'\data" "'+$test+'\paper" "'+$paper+'"'}
    $app=[PreviewDesktop]::new($editor,$arguments,"$slotDir\app")
    try{
        $h=Wait-PreviewControl 'test window' { $hwnd=$app.Editor();if($hwnd -ne [IntPtr]::Zero){$hwnd} } 40
        $app.Resize(1450,820)
        $window=[Windows.Automation.AutomationElement]::FromHandle($h)
        $null=Get-PreviewElements
        Wait-EditorButton '^Project Search$' | Out-Null
        if($updates){
            Test-UpdateButtons
            $app.CheckAlive('completing installation requests')
            Test-EditorLog $log
            return
        }
        if(!$allTests -and $settings -and $Only.Count -eq 1){
            Test-SettingsButtons
            $app.CheckAlive('completing settings clicks')
            Test-EditorLog $log
            return
        }
        Wait-PreviewControl 'Typst language' { Get-EditorButton '^Language: Typst$' } 40 | Out-Null
        $app.Resize($PreviewWidth,$PreviewHeight)
        $size=$app.WindowSize()
        $layout=@{Width=$size[0]; Height=$size[1]; Shrink=$false}
        Write-Host "Preview client $($app.ClientSize() -join 'x')"
        Start-Sleep -Milliseconds 800
        if($liveCache){
            Test-LiveCache
            Test-EditorLog $log
            if((Get-FileHash -LiteralPath $paper).Hash -ne $before){throw 'The unsaved edits reached disk'}
            return
        }
        if($cover){
            try { Test-CoverCursor } catch {
                if(Test-Path -LiteralPath $log){
                    Select-String -LiteralPath $log -Pattern 'Live (paint rev|jump page|cursor ring)' |
                        Select-Object -Last 12 -ExpandProperty Line | Write-Host
                }
                throw
            }
            Test-EditorLog $log
            if((Get-FileHash -LiteralPath $paper).Hash -ne $before){throw 'Navigation changed the source'}
            return
        }
        if($research){
            Test-ResearchPaper
            Test-EditorLog $log
            return
        }
        if($writing){
            Test-NativeWriting
            Test-EditorLog $log
            return
        }
        if($evidence){
            Test-EvidencePaper
            Test-EditorLog $log
            return
        }
        if($manuscript){
            Test-ManuscriptCheck
            if((Get-FileHash -LiteralPath $paper).Hash -ne $before -or
               (Get-FileHash -LiteralPath $chapter).Hash -ne $chapterBefore){
                throw 'Checking the unsaved manuscript changed a source file'
            }
            Test-EditorLog $log
            Write-Host 'PASS manuscript check on unsaved main, Unicode diagnostic and chapter navigation'
            return
        }
        if($allTests -or $Only -contains 'Tools'){
            # Test-only keymap. The empty chemistry form needs no packages or network.
            $app.Key(117)
            Wait-ToolRow '^Structure$' | Out-Null
            $app.Key(27)
            Wait-PreviewControl 'dismiss chemistry picker' {!(Get-PreviewElements | Where-Object Name -eq 'Structure')} | Out-Null
            $app.CheckAlive('closing the chemistry dialog')
        }
        $app.Key(119)
        Wait-PreviewReady -Source
        if($allTests -or $Only -contains 'Reports'){Test-ReportPopovers}
        $cases=[ordered]@{
            'Insert table'='^Apply table$'
            'Writing tools…'='Citations and bibliography'
            'Research tools…'='Scientific plots'
            'Citations…'='^Insert bibliography$'
            'Edit table…'='^Apply table$'
            'Outline'='Paper.+main\.typ:'
            'Insert image'='^Optimize a copy…$'
        }
        if($allTests -or $Only -contains 'Tools'){$Only=@($cases.Keys)}
        else{$Only=@($Only | Where-Object {$_ -notin 'Reader','Preview','Settings','Reports'})}
        foreach($name in $Only){
            if(!$cases.Contains($name)){throw "Unknown test case $name"}
            Write-Host "Testing preview > $name"
            $entry=Get-PreviewMenuEntry $name
            $app.Click($entry.X,$entry.Y)
            if($name -eq 'Insert image'){
                Test-ImageOptimizer
            }else{
                $label=$cases[$name]
                Wait-PreviewControl "$name picker" {
                    Get-PreviewElements | Where-Object { $_.Name -match $label } | Select-Object -First 1
                } 25 | Out-Null
                $app.Key(27)
                Wait-PreviewControl "close $name picker" {
                    -not (Get-PreviewElements | Where-Object { $_.Name -match $label })
                } | Out-Null
            }
            $app.CheckAlive($name)
            # Closing a writing tool can put focus back in the source.
            Expand-PreviewPane
        }
        $app.CheckAlive('completing preview clicks')
        if($Only.Count){Write-Host "PASS $($Only.Count) preview menu clicks and dialog cancellations"}
        if($preview){Test-PreviewButtons}
        if($settings){Test-SettingsButtons}
        $app.CheckAlive('completing preview tests')
        Test-EditorLog $log
        if((Get-FileHash -LiteralPath $paper).Hash -ne $before){throw 'Cancelling a dialog changed the source'}
    }finally{
        $app.Dispose()
    }
}
