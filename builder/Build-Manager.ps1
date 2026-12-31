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
$metadata=cargo metadata --format-version 1 --locked --no-deps --manifest-path "$root\manager\Cargo.toml" | ConvertFrom-Json
$appVersion=($metadata.packages | Where-Object name -eq 'vez-manager').version
if($LASTEXITCODE -or $appVersion -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$'){throw 'Invalid Vez version'}
[IO.File]::WriteAllText("$stage\Tinymist.cs", ('internal static partial class Manager { const string TinymistVersion="' + $compilerVersion + '"; internal const string AppVersion="' + $appVersion + '"; }'))
foreach($assembly in 'System.Windows.Forms','System.Drawing','System.Web.Extensions','Microsoft.CSharp','System.Net.Http','System.IO.Compression','System.IO.Compression.FileSystem'){
    $opts+="/reference:$assembly.dll"
}
if($Test){$opts+='/define:TEST'}
$target="$stage\native"
$oldFlags=$env:CARGO_ENCODED_RUSTFLAGS
try{
    $features=@()
    if($Test){
        $features=@('--features','fixture')
    }else{
        $env:CARGO_ENCODED_RUSTFLAGS=@("--remap-path-prefix=$root=/vez","--remap-path-prefix=$env:USERPROFILE=/home/builder") -join [char]31
    }
    cargo build --release --locked --manifest-path "$root\manager\Cargo.toml" --bin vez-console --target-dir $target @features
    if($LASTEXITCODE){throw 'Console launcher build failed'}
    Copy-Item -LiteralPath "$target\release\vez-console.exe" -Destination "$stage\vez.exe" -Force
    if(!$Test){
        if([Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes("$stage\vez.exe")).Contains('ZTM_TEST_')){
            throw 'Test profile support leaked into the console launcher'
        }
        python -B "$PSScriptRoot\cli_notices.py" --manager --out "$out\manager-notices.zip"
        if($LASTEXITCODE){throw 'Could not collect manager dependency notices'}
    }
}finally{$env:CARGO_ENCODED_RUSTFLAGS=$oldFlags}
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
