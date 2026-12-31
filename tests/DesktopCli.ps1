# SPDX-License-Identifier: GPL-3.0-or-later
# Run in a fresh pwsh process with a disposable, manager-free trial.
param([Parameter(Mandatory)][string]$Slot)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/Scratch.ps1"
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
Add-Type -Path "$PSScriptRoot/PreviewDesktop.cs"
$trialRoot=(Resolve-Path -LiteralPath $Slot).Path
# The upstream stable release and Vez both use Zed.exe. Only the patched
# dev channel's named pipe can receive requests from this client.
$env:ZED_RELEASE_CHANNEL='dev'
foreach($item in 'app/zed.exe','app/cli.exe','app/vez.exe','app/vez-pdf.exe','runtime/tinymist.exe','typst-index.inc'){
    if(!(Test-Path -LiteralPath "$trialRoot/$item" -PathType Leaf)){throw "Missing $item"}
}
if((Test-Path -LiteralPath "$trialRoot/app/TypstTools.exe") -or (Test-Path -LiteralPath "$trialRoot/profile")){
    throw 'Use a new disposable slot without a profile or Windows helper'
}
$profileDir=(New-Item -ItemType Directory -Path "$trialRoot/profile").FullName
try{
    $cfg="$profileDir/config"
    New-Item -ItemType Directory -Path $cfg,"$profileDir/extensions/installed" | Out-Null
    Copy-Item -LiteralPath "$trialRoot/runtime/typst" -Destination "$profileDir/extensions/installed" -Recurse
    Copy-Item -LiteralPath "$trialRoot/typst-index.inc" -Destination "$profileDir/extensions/index.json"
    [IO.File]::SetLastWriteTimeUtc("$profileDir/extensions/index.json",[datetime]::UtcNow)
    @{telemetry=@{diagnostics=$false;metrics=$false};disable_ai=$true;auto_update=$false;auto_install_extensions=@{html=$false};suggest_extensions=$false
      session=@{trust_all_worktrees=$true;restore_unsaved_buffers=$false}
      lsp=@{tinymist=@{binary=@{path="$trialRoot\runtime\tinymist.exe";arguments=@('lsp')}}}
    } | ConvertTo-Json -Depth 12 | Set-Content "$cfg/settings.json" -Encoding utf8NoBOM
    $env:ZED_EXPERIMENTAL_A11Y='1'
    $env:ZED_STATELESS=$null
    $env:ZED_TYPST_MANAGED=$null
    $env:ZED_LOG='info,zed::zed::open_listener=debug'
    foreach($cmd in 'open','preview'){
        Invoke-VezFixture desktop {
            param($test)
            $instance=$null
            if([Threading.Mutex]::TryOpenExisting('Nevaseme-Vez-Instance-Mutex',[ref]$instance)){
                $instance.Dispose()
                throw 'Another Vez instance is already accepting requests'
            }
            $env:LOCALAPPDATA="$test\local"
            $paper="$test\確認 $cmd.typ"
            [IO.File]::WriteAllText($paper,"= Test`n`nFirst`n#pagebreak()`nSecond")
            $hash=(Get-FileHash -LiteralPath $paper).Hash
            $app=[PreviewDesktop]::new("$trialRoot\app\vez.exe",($cmd+' "'+$paper+'" --json'),"$trialRoot\app")
            try{
                if(!$app.WaitForExit(12000)){Write-Host "CLI pending with $($app.Titles())"}
                $app.WaitForCommand()
                $timer=[Diagnostics.Stopwatch]::StartNew()
                $ok=$false
                do{
                    $handle=$app.LaunchedWindow([IO.Path]::GetFileName($paper))
                    if($handle -ne [IntPtr]::Zero){
                        $app.Resize(1800,950)
                        $window=[Windows.Automation.AutomationElement]::FromHandle($handle)
                        $nodes=$window.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
                        $names=@($nodes | ForEach-Object {try{$_.Current.Name}catch [Windows.Automation.ElementNotAvailableException]{}})
                        $ok=if($cmd -eq 'open'){$names -contains 'Project Search'}else{$names -contains '1 / 2'}
                    }
                    if(!$ok){Start-Sleep -Milliseconds 400}
                }while(!$ok -and $timer.Elapsed.TotalSeconds -lt 45)
                if(!$ok){throw "No $cmd result. Windows $($app.Titles())"}
                if((Get-FileHash -LiteralPath $paper).Hash -ne $hash){throw 'The source changed'}
                Write-Host "PASS real desktop $cmd request without manager or TypstTools"
            }catch{
                Write-Host "Desktop shows $($app.Titles())"
                Get-Content "$profileDir/logs/Zed.log" -ErrorAction SilentlyContinue |
                    Where-Object {$_ -notmatch 'cursor position|Failed to map keystroke'} | Select-Object -Last 10
                throw
            }finally{
                $app.Dispose()
                # Closing the private job stops Zed asynchronously. Give the
                # child processes time to release their profile and worktree.
                Start-Sleep -Milliseconds 750
            }
        }
    }
}finally{
    $item=Get-Item -LiteralPath $profileDir
    if($item.Parent.FullName -ne $trialRoot -or $item.Name -ne 'profile' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected trial profile'}
    for($attempt=0;;$attempt++){
        try{Remove-Item -LiteralPath $profileDir -Recurse -Force;break}
        catch{if($attempt -ge 12){throw}; Start-Sleep -Milliseconds 400}
    }
}
