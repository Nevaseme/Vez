[CmdletBinding()]
param([switch]$PackagedCli)
$ErrorActionPreference='Stop'
$base=Split-Path $PSScriptRoot
. "$PSScriptRoot/Scratch.ps1"
Invoke-VezFixture tools {
param($test)
$env:ZTM_TEST_ROOT=$test
$compiler="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
& $compiler /nologo /platform:x64 /codepage:65001 /define:SETUP /reference:System.Drawing.dll /reference:System.Windows.Forms.dll "/out:$test\SetupButtons.exe" "$base\manager\SetupForm.cs" "$PSScriptRoot\SetupButtons.cs"
if($LASTEXITCODE){throw 'Setup button tests failed to build'}
& "$test\SetupButtons.exe" $test
if($LASTEXITCODE){throw 'Setup button tests failed'}
& "$base\builder\Build-Tools.ps1" -Test
Copy-Item -LiteralPath "$base/.build/runtime/pdfium.dll" -Destination "$base/.build/editor-test/pdfium.dll" -Force
& "$base\.build\editor-test\TypstTools.exe" test $env:ZTM_TEST_ROOT
if($LASTEXITCODE){throw 'Typst tool tests failed'}
& "$base\builder\Build-Manager.ps1" -Test
if($PackagedCli){
    Copy-Item -LiteralPath "$base/out/vez.exe","$base/out/core/app/vez-pdf.exe" -Destination "$base/.build/editor-test" -Force
}else{
    & "$base/builder/Build-Cli.ps1" -Test
}
python -X utf8 "$PSScriptRoot/cli.py" $test
if($LASTEXITCODE){throw 'Vez CLI tests failed'}
}
