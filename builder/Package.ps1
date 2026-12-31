# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Tag,[Parameter(Mandatory)][string]$Builder)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$root=Split-Path $PSScriptRoot
$tools=New-Item -ItemType Directory -Force "$root\.build\runtime"
. "$PSScriptRoot/Runtime.ps1"
Get-Pinned 'https://api.zed.dev/extensions/typst/0.2.2/download' "$tools\typst.tar.gz" '39C313EA23B3BF32E9C2222837DBD65845A14423E6DFCC79D37BB460787A3031'
Get-Tinymist $tools.FullName
Get-Pinned 'https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8230/pdfium-win-x64.tgz' "$tools\pdfium-win-x64.tgz" '87E9E231C61305FB571CD18E2FA19F9D95A2F3604BD2214A82153DA9BFAEBDFA'
& "$PSScriptRoot\Build-Manager.ps1"
& "$PSScriptRoot\Build-Tools.ps1"
& "$PSScriptRoot\Build-Cli.ps1"
$managerVersion=[Reflection.AssemblyName]::GetAssemblyName("$root\out\Zed-Typst-Manager.exe").Version.ToString(4)
python "$PSScriptRoot\Package.py" --tag $Tag --builder $Builder --manager-version $managerVersion
if($LASTEXITCODE){throw 'Cannot prepare release'}
