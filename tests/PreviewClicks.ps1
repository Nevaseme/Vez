# SPDX-License-Identifier: GPL-3.0-or-later
# Exercise the packaged editor on a private desktop. Run as a separate pwsh
# process so test-only environment variables never reach other commands.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Slot,
    [string[]]$Only
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/Scratch.ps1"
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/PreviewDesktop.cs"
$slotDir=(Resolve-Path -LiteralPath $Slot).Path
$editor="$slotDir\app\Zed.exe"
$server="$slotDir\runtime\tinymist.exe"
foreach($path in $editor,$server,"$slotDir\app\TypstTools.exe"){
    if(!(Test-Path -LiteralPath $path -PathType Leaf)){throw "Missing $path"}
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
        Write-Host ("Controls: "+($labels -join ", "))
    }
    throw "Timed out waiting for $Step"
}
function Get-PreviewElements {
    $nodes=$window.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
    foreach($node in $nodes){
        try{$e=$node.Current;$r=$e.BoundingRectangle}
        catch [Windows.Automation.ElementNotAvailableException]{continue}
        if(!$r.IsEmpty -and $r.Width -gt 0 -and $r.Height -gt 0){
            [pscustomobject]@{Type=$e.ControlType.ProgrammaticName;Name=$e.Name;X=[int]($r.X+$r.Width/2);Y=[int]($r.Y+$r.Height/2)}
        }
    }
}
function Get-PreviewMenuEntry([string]$Name){
    # GPUI can restore focus to the editor while creating the split. Wait
    # for a stable layout and a visible menu before invoking a command.
    $state=@{last='';timer=[Diagnostics.Stopwatch]::StartNew()}
    $app.FocusPreview()
    Wait-PreviewControl "preview menu > $Name" {
        $items=@(Get-PreviewElements)
        $menu=@($items | Where-Object Type -eq 'ControlType.MenuItem')
        if($menu.Count){
            $menu | Where-Object Name -eq $Name | Select-Object -First 1
            return
        }
        $buttons=@($items | Where-Object Type -eq 'ControlType.Button')
        $live=$buttons | Where-Object Name -eq 'Live' | Select-Object -First 1
        if(!$live){
            if($state.timer.ElapsedMilliseconds -gt 850){
                $app.FocusPreview()
                $state.timer.Restart()
            }
            $state.last=''
            return
        }
        $tools=$buttons | Where-Object Name -eq 'Tools' | Select-Object -First 1
        if(!$tools){
            # Earlier releases did not label the ellipsis.
            $tools=$buttons | Where-Object {$_.Y -eq $live.Y -and $_.X -gt $live.X} | Sort-Object X | Select-Object -Last 1
        }
        if(!$tools){return}
        $position="$($tools.X),$($tools.Y)"
        if($state.last -eq $position -and $state.timer.ElapsedMilliseconds -gt 500){
            $app.Click($tools.X,$tools.Y)
            $state.timer.Restart()
        }
        $state.last=$position
    } 20
}
Invoke-VezFixture check {
    param($test)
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
    @{telemetry=@{diagnostics=$false;metrics=$false};disable_ai=$true;auto_update=$false
      session=@{trust_all_worktrees=$true;restore_unsaved_buffers=$false}
      lsp=@{tinymist=@{binary=@{path=$server;arguments=@('lsp')}}}
    } | ConvertTo-Json -Depth 12 | Set-Content "$cfg\settings.json" -Encoding utf8NoBOM
    '[{"bindings":{"f8":"typst::OpenPreviewToTheSide"}}]' | Set-Content "$cfg\keymap.json" -Encoding utf8NoBOM
    $paper="$test\paper\main.typ"
    [IO.File]::WriteAllText($paper,"= Paper`n`nA short paragraph.")
    $before=(Get-FileHash -LiteralPath $paper).Hash
    $log="$test\data\logs\Zed.log"
    $arguments='--user-data-dir "'+$test+'\data" "'+$paper+'"'
    $app=[PreviewDesktop]::new($editor,$arguments,"$slotDir\app")
    try{
        $h=Wait-PreviewControl 'test window' { $hwnd=$app.Editor();if($hwnd -ne [IntPtr]::Zero){$hwnd} } 40
        $app.Resize(1450,820)
        Wait-PreviewControl 'language server' {
            if((Test-Path $log) -and (Select-String -LiteralPath $log -Pattern 'starting language server process.*tinymist' -Quiet)){return $true}
        } 45 | Out-Null
        $app.Key(119)
        Wait-PreviewControl 'preview' {
            Select-String -LiteralPath $log -Pattern 'Typst preview tracking editor' -Quiet
        } 25 | Out-Null
        $window=[Windows.Automation.AutomationElement]::FromHandle($h)
        $null=Get-PreviewElements
        $app.Resize(1500,835)
        $cases=[ordered]@{
            'Insert table'='表を挿入'
            'Writing tools…'='Writing tools'
            'Citations…'='Citations'
            'Edit table…'='Edit table'
            'Outline'='原稿の見出し'
            'Insert image'='画像の最適化'
        }
        if(!$Only){$Only=@($cases.Keys)}
        foreach($name in $Only){
            if(!$cases.Contains($name)){throw "Unknown test case $name"}
            Write-Host "Testing preview > $name"
            $entry=Get-PreviewMenuEntry $name
            $app.Click($entry.X,$entry.Y)
            $dialog=Wait-PreviewControl "$name dialog" {
                $handle=$app.Dialog($cases[$name])
                if($handle -ne [IntPtr]::Zero){$handle}
            }
            $tool=$app.DialogProcess($dialog)
            try{
                if($name -eq 'Insert image'){
                    $picker=Wait-PreviewControl 'image file picker' {
                        $popup=$app.FilePicker($dialog)
                        if($popup -ne [IntPtr]::Zero){$popup}
                    }
                    $app.CloseDialog($picker)
                    Wait-PreviewControl 'closing file picker' { $app.Enabled($dialog) } | Out-Null
                }
                $app.CloseDialog($dialog)
                if(!$tool.WaitForExit(10000)){throw "$name did not close"}
                if($tool.ExitCode){throw "$name exited with code $($tool.ExitCode)"}
            }finally{
                $tool.Dispose()
            }
            $app.CheckAlive($name)
        }
        Get-PreviewMenuEntry 'Refresh' | Out-Null
        $app.Key(27)
        $app.CheckAlive('completing preview clicks')
        if(Select-String -LiteralPath $log -Pattern 'panicked at|while it is already being updated|ERROR \[zed::typst_preview' -Quiet){
            throw 'Preview error in Zed.log'
        }
        if((Get-FileHash -LiteralPath $paper).Hash -ne $before){throw 'Cancelling a dialog changed the source'}
        Write-Host "PASS $($Only.Count) preview menu clicks and dialog cancellations"
    }finally{
        $app.Dispose()
    }
}
