# SPDX-License-Identifier: GPL-3.0-or-later
# Validate both PE resources without loading code from either executable.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
$product=$null
foreach($name in 'Zed-Typst-Manager.exe','Vez-Setup.exe'){
    $file=Get-Item -LiteralPath (Join-Path $Directory $name)
    if($file.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Unexpected link for $name"}
    $info=[Diagnostics.FileVersionInfo]::GetVersionInfo($file.FullName)
    $version="$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart)"
    if($info.ProductName -cne 'Vez' -or $info.OriginalFilename -cne $name -or
       $info.ProductVersion -cne $version -or $info.FilePrivatePart -ne 0 -or
       ($product -and $product -cne $version)){throw "Inconsistent Vez PE version for $name"}
    $product=$version
}
# The leading protocol generation belongs to state.json, not the display version.
"3.$product"
