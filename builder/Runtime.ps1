# SPDX-License-Identifier: GPL-3.0-or-later
function Get-Pinned([string]$url,[string]$path,[string]$sha){
    if(!(Test-Path -LiteralPath $path)){
        Invoke-WebRequest -Uri $url -OutFile $path -TimeoutSec 240 -MaximumRetryCount 2
    }
    if((Get-FileHash -LiteralPath $path).Hash -ne $sha){throw "Unexpected checksum: $url"}
}
function Get-Tinymist([string]$tools){
    Get-Pinned 'https://github.com/Myriad-Dreamin/tinymist/releases/download/v0.15.14/tinymist-x86_64-pc-windows-msvc.zip' "$tools\tinymist.zip" 'BE57E4A5776EBEBC231E9562F67454BF65F77633F5C29951E9C4DBA9A83A99D1'
    $zip=[IO.Compression.ZipFile]::OpenRead("$tools\tinymist.zip")
    try{[IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry('tinymist.exe'),"$tools\tinymist.exe",$true)}finally{$zip.Dispose()}
}
