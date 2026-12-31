# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputFile,[switch]$FirstManager)
$ErrorActionPreference='Stop'
if(Test-Path -LiteralPath $OutputFile){throw 'Expected an empty launcher fixture'}
$kits=(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots').KitsRoot10
$rc=Get-ChildItem -Path "$kits\bin\10.*\x64\rc.exe" -File |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if(!$rc){throw 'Install the Windows SDK resource compiler'}
$resource="$OutputFile.res"
$options=if($FirstManager){@('/d','FIRST_MANAGER')}else{@()}
& $rc.FullName /nologo @options /fo $resource "$PSScriptRoot\legacy_launcher.rc"
if($LASTEXITCODE){throw 'Legacy PE resources failed to build'}
& rustc --edition=2024 -C debuginfo=0 -C "link-arg=$resource" "$PSScriptRoot\legacy_launcher.rs" -o $OutputFile
if($LASTEXITCODE){throw 'Legacy launcher failed to build'}
$version=if($FirstManager){'2.0.0.0'}else{'2.4.0.0'}
$info=[Diagnostics.FileVersionInfo]::GetVersionInfo($OutputFile)
if($info.FileVersion -cne $version -or $info.ProductName -cne 'Zed Typst'){throw 'Wrong legacy PE version'}
