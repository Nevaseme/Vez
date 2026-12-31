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
New-Item -ItemType Directory -Path "$base/.build/editor-test" -Force | Out-Null
cargo test --locked --manifest-path "$base\manager\Cargo.toml" --target-dir "$base\.build\manager\native"
if($LASTEXITCODE){throw 'Native manager tests failed'}
& "$base\builder\Build-Manager.ps1" -Test
if($PackagedCli){
    Copy-Item -LiteralPath "$base/out/vez.exe","$base/out/core/app/vez-pdf.exe" -Destination "$base/.build/editor-test" -Force
}else{
    & "$base/builder/Build-Cli.ps1" -Test
}
python -X utf8 "$PSScriptRoot/cli.py" $test
if($LASTEXITCODE){throw 'Vez CLI tests failed'}
# A directory junction must not redirect an otherwise valid slot to another CLI.
$records="$test\profile"
$state=Get-Content -LiteralPath "$records\state.json" -Raw | ConvertFrom-Json
$versions=Join-Path $state.installDir 'versions'
$aliasId='aaaaaaaaaaaaaabb'
New-Item -ItemType Junction -Path "$versions\$aliasId" -Target "$versions\$($state.current.directory)" | Out-Null
$state.current.directory=$aliasId
$state | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$records\state.json" -Encoding utf8NoBOM
$env:ZTM_TEST_ROOT=$records
$answer=& "$($state.installDir)\bin\vez.exe" capabilities --json
if($LASTEXITCODE -ne 1 -or ($answer | ConvertFrom-Json).ok -ne $false){throw 'CLI followed a linked slot'}
Write-Output 'PASS native launcher rejects a junction'
}
# Actions forwards the last native exit code. The final negative test expects
# code 1. Return success only after all assertions and fixture cleanup passed.
exit 0
