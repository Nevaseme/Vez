# SPDX-License-Identifier: GPL-3.0-or-later
# Exercise the same routing as the desktop tests without starting Windows.
$ErrorActionPreference='Stop'
. "$PSScriptRoot/EditorButtons.ps1"
function Invoke-EditorButton($Label,$Type='Button'){"$Type $Label"}
function Invoke-ToolsEntry($Name){"Tools $Name"}

# In the narrow layout the same actions live in two different menus.
$bar=@('Live','1 / 3','62%','Pause following','Find (Ctrl+F)','Tools')
$wide=$bar+@('Save PDF','Zoom in','Zoom out')
foreach($layout in 'wide','compact'){
    $buttons=if($layout -eq 'wide'){$wide}else{$bar}
    $placement=Get-PreviewLayout $buttons
    if($placement -ne $layout){throw "Wrong toolbar for $layout"}
    foreach($name in 'Save PDF','Zoom in','Zoom out'){
        $result=(Invoke-PreviewAction $placement $name) -join '|'
        $expected=if($layout -eq 'wide'){"Button ^$name$"}
                  elseif($name -eq 'Save PDF'){'Tools Save PDF'}
                  else{"Button ^\d+%$|MenuItem ^$name$"}
        if($result -cne $expected){throw "Expected $expected, got $result"}
    }
}
foreach($missing in 'Live','Tools','62%','Zoom in','Zoom out','Save PDF'){
    if(Get-PreviewLayout ($wide -ne $missing)){throw "Incomplete toolbar accepted without $missing"}
}
# The first row may be above y=145 on a small desktop. It must remain
# clickable after scrolling back from the bottom at any display scale.
foreach($scale in 1,1.25,1.5,2){
    $height=[int](30*$scale)
    $first=[int](108*$scale)
    $top=$first-$height/2
    foreach($case in @(@($first,0),@(($top-1),-1),@(480,0),@(765,1))){
        if((Get-SettingsScroll $case[0] $height $top 768) -ne $case[1]){
            throw "Wrong settings scroll direction at scale $scale, y=$($case[0])"
        }
    }
}
Write-Host 'PASS compact and wide toolbars, incomplete frames and settings viewport'
