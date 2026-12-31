# SPDX-License-Identifier: GPL-3.0-or-later
# Run only against the TEST controller and a synthetic file.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$TestManager,[Parameter(Mandatory)][string]$Folder)
$ErrorActionPreference='Stop'
$asm=[Reflection.Assembly]::Load([IO.File]::ReadAllBytes($TestManager))
$remove=$asm.GetType('Manager',$true).GetNestedType('Removal','NonPublic')
$probe=$remove.GetMethod('CheckExclusive',[Reflection.BindingFlags]'NonPublic, Static').CreateDelegate([Action[string]])
$path=Join-Path $Folder 'temporary-reader.bin'
[IO.File]::WriteAllText($path,'keep')
$reader=[IO.File]::Open($path,'Open','Read','Read')
$started=[Threading.ManualResetEventSlim]::new()
try {
    $job=Start-ThreadJob -ArgumentList $reader,$started -ScriptBlock {
        param($file,$signal)
        $signal.Set()
        Start-Sleep -Milliseconds 250
        $file.Dispose()
    }
    if(!$started.Wait(10000)){throw 'Transient reader did not start'}
    $probe.Invoke($path)
    $job | Receive-Job -Wait -ErrorAction Stop
} finally {
    if($job){Remove-Job -Job $job -Force}
    $reader.Dispose()
    $started.Dispose()
}
if([IO.File]::ReadAllText($path) -cne 'keep'){throw 'Preflight changed the file'}
$missing=Join-Path $Folder 'missing-reader.bin'
try{
    $probe.Invoke($missing)
    throw 'Missing file was treated as available'
}catch{
    if($_.Exception.GetBaseException() -isnot [IO.FileNotFoundException]){throw}
}
Write-Host 'PASS transient reader released, missing file rejected, no mutation during preflight'
