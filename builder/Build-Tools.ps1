# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([switch]$Test)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dir=if($Test){"$root\.build\editor-test"}else{"$root\out"}
New-Item -ItemType Directory -Force $dir |Out-Null
$exe="$dir\TypstTools.exe"
$compiler="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$opts=@('/nologo','/platform:x64','/target:exe','/optimize+','/codepage:65001',"/out:$exe",
    '/reference:System.Windows.Forms.dll','/reference:System.Drawing.dll','/reference:System.Web.Extensions.dll')
$opts+="/resource:$root\src\chemical_names.tsv,Vez.ChemicalNames","/resource:$root\tools\rdkit_worker.py,Vez.Rdkit"
$opts+="/resource:$root\tools\research\packages.tsv,Vez.Research.packages"
foreach($resource in Get-ChildItem "$root/tools/research" -File -Filter '*.py'){
    if ($resource.Name -eq 'portable.py') { continue }
    $opts+="/resource:$($resource.FullName),Vez.Research.$($resource.BaseName)"
}
if($Test){$opts+='/define:TEST';$opts+="$root\tests\ToolTests.cs";$opts+="$root\tests\ButtonTests.cs"}
$opts+='/reference:System.IO.Compression.dll','/reference:System.Net.Http.dll'
$wpf=Join-Path (Split-Path $compiler) 'WPF'
foreach($name in 'PresentationFramework','PresentationCore','WindowsBase'){
    $opts+="/reference:$wpf\$name.dll"
}
$opts+='/reference:System.Xaml.dll'
$sources = (Get-ChildItem "$root/tools" -Filter '*.cs' -File | Sort-Object Name).FullName
& $compiler @opts @sources
if($LASTEXITCODE){throw 'Typst tools build failed'}
if(!$Test -and [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($exe)).Contains('ZTM_TEST_')){throw 'Test environment support leaked into release'}
Get-Item -LiteralPath $exe|Select-Object Name,Length
