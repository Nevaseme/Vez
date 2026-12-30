# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([switch]$Test)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$stage=New-Item -ItemType Directory -Force "$root\.build\manager"
$out=New-Item -ItemType Directory -Force "$root\out"
& "$PSScriptRoot\DrawIcon.ps1" -IconPath "$stage\manager.ico" -PngPath "$stage\manager.png" -ManagerIcon
& "$PSScriptRoot\DrawIcon.ps1" -IconPath "$stage\editor.ico" -PngPath "$stage\editor.png"
$compiler="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$opts=@('/nologo','/platform:x64','/target:winexe','/optimize+','/codepage:65001',"/win32icon:$stage\editor.ico")
$opts+="/resource:$stage\editor.ico,editor.ico"
$opts+="/resource:$stage\manager.ico,manager.ico"
$compilerVersion=(Get-Content -Raw "$PSScriptRoot/tinymist.json" | ConvertFrom-Json).version
if ($compilerVersion -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid Tinymist version' }
[IO.File]::WriteAllText("$stage\Tinymist.cs", ('internal static partial class Manager { const string TinymistVersion="' + $compilerVersion + '"; }'))
foreach($assembly in 'System.Windows.Forms','System.Drawing','System.Web.Extensions','Microsoft.CSharp','System.Net.Http','System.IO.Compression','System.IO.Compression.FileSystem'){
    $opts+="/reference:$assembly.dll"
}
if($Test){$opts+='/define:TEST'}
& $compiler /nologo /platform:x64 /target:exe /optimize+ /codepage:65001 /reference:System.Web.Extensions.dll "/out:$stage\vez.exe" "$root\manager\Shell.cs"
if($LASTEXITCODE){throw 'Console launcher build failed'}
$opts+="/resource:$stage\vez.exe,vez.exe"
foreach($kind in 'Manager','Setup'){
    $exe=if($Test){"$stage\$kind.test.exe"}elseif($kind -eq 'Setup'){"$out\Vez-Setup.exe"}else{"$out\Zed-Typst-Manager.exe"}
    $extra=@("/win32manifest:$root\manager\Manager.manifest","$root\manager\SetupForm.cs","$root\manager\Explorer.cs")
    if($kind -eq 'Setup'){$extra+='/define:SETUP'}
    & $compiler @opts "/out:$exe" "$root\manager\Feed.cs" "$root\manager\Manager.cs" "$root\manager\Launcher.cs" "$root\manager\Maintenance.cs" "$stage\Tinymist.cs" "$root\manager\Integration.cs" "$root\manager\Profiles.cs" "$root\manager\I18n.cs" @extra
    if($LASTEXITCODE){throw "$kind build failed"}
    if(!$Test -and [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($exe)).Contains('ZTM_TEST_')){throw 'Test environment support leaked into release'}
    Get-Item -LiteralPath $exe|Select-Object Name,Length
}
