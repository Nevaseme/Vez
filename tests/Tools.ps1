[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$base=Split-Path $PSScriptRoot
. "$PSScriptRoot/Scratch.ps1"
Invoke-VezFixture tools {
param($test)
$env:ZTM_TEST_ROOT=$test
& "$base\builder\Build-Tools.ps1" -Test
Copy-Item -LiteralPath "$base/.build/runtime/pdfium.dll" -Destination "$base/.build/editor-test/pdfium.dll" -Force
& "$base\.build\editor-test\TypstTools.exe" test $env:ZTM_TEST_ROOT
if($LASTEXITCODE){throw 'Typst tool tests failed'}
& "$base\builder\Build-Manager.ps1" -Test
python -X utf8 "$PSScriptRoot/cli.py" $test
if($LASTEXITCODE){throw 'Vez CLI tests failed'}
}
