# SPDX-License-Identifier: GPL-3.0-or-later
# Exercise the same routing as the desktop tests without starting Windows.
$ErrorActionPreference='Stop'
. "$PSScriptRoot/EditorButtons.ps1"
. "$PSScriptRoot/../builder/Patch.ps1"
if ((Add-At "  fn test() {`n    run();`n}" "    fn test() {`n        run();" ' done') -cne "  fn test() {`n    run(); done`n}") {
    throw 'Indentation change broke a whole-line patch'
}
foreach ($body in @("  run();`n  run();", '  skip();', '  run(); // changed')) {
    $blocked=$false
    try { $null=Add-At $body '    run();' ' extra' } catch { $blocked=$true }
    if (!$blocked) {throw 'Accepted missing or ambiguous patch anchor'}
}
$manifest="[dependencies]`nserde.workspace = true`n[dev-dependencies]`nlibloading = '0.8'`n"
$patched=Add-CrateDependency $manifest 'libloading' 'libloading = "0.8"'
if ($patched -ceq $manifest -or (Add-CrateDependency $patched 'libloading' 'libloading = "0.8"') -cne $patched -or
    (Add-CrateDependency $patched 'serde' 'serde = "1"') -cne $patched) {throw 'Invalid Cargo dependency insertion'}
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
# Replay a split that was created but has no accessible controls until
# the test focuses it. Check the actual test keymap, in order.
$driver=Get-Content "$PSScriptRoot/PreviewClicks.ps1" -Raw
$maps=($driver -split "'" | Where-Object { $_.StartsWith('[{"bindings":') } | ConvertFrom-Json).bindings
$bindings=@($maps | Where-Object f8 -eq 'typst::OpenPreviewToTheSide')
$session=@($maps | Where-Object f9 -eq 'zed::Quit')
if($bindings.Count -ne 1 -or $session.Count -ne 1 -or $session[0].f8 -ne 'editor::Delete' -or $session[0].f6 -ne 'workspace::Save'){
    throw 'Check the preview and session test keymaps'
}
$bindings=$bindings[0]
$app=[pscustomobject]@{actions=[Collections.Generic.List[string]]::new()}
$app | Add-Member ScriptMethod Key {
    param($code)
    $key='f'+($code-111)
    $this.actions.Add($bindings.$key)
}
function Wait-PreviewControl($step,$probe,$seconds){
    if(!(& $probe)){throw "Unexpected wait for $step"}
}
function Get-EditorButton($label){
    if($app.actions.Count -eq 2 -and '1 / 3' -match $label){return $true}
}
$log="$PSScriptRoot/../src/typst_preview.rs" # includes the real startup signal
Wait-PreviewReady -Source
if(($app.actions -join ',') -ne 'workspace::ActivatePaneRight,workspace::ZoomIn'){
    throw "Wrong preview focus sequence: $($app.actions)"
}
Write-Host 'PASS compact and wide toolbars, incomplete frames, settings viewport and cached preview pane'

# The folder input now runs in the same process as Settings. Its title can
# change with the language. Ignore old handles and ambiguous transitions.
$known=@([IntPtr]11,[IntPtr]22)
if((Get-NewEditorWindow $known @([IntPtr]22,[IntPtr]33,[IntPtr]11)) -ne [IntPtr]33){
    throw 'Did not select the new editor-owned input'
}
if((Get-NewEditorWindow $known $known) -or (Get-NewEditorWindow $known @([IntPtr]33,[IntPtr]44))){
    throw 'An unrelated editor window could be closed'
}
Write-Host 'PASS in-process input selection'
