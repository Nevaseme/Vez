# Only operate on a private checkout created by builder/Build-Editor.ps1.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Source)
$ErrorActionPreference = 'Stop'
$Source = (Resolve-Path -LiteralPath $Source).Path
$basePath = $PSScriptRoot
$build = (Resolve-Path -LiteralPath (Join-Path $basePath '.build')).Path
$comparison = if ($env:OS -eq 'Windows_NT') { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
if (-not $Source.StartsWith($build + [IO.Path]::DirectorySeparatorChar, $comparison)) {
    throw "Expected a checkout under $build"
}
$python = if (Get-Command python -ErrorAction Ignore) { 'python' } else { 'python3' }
& $python "$PSScriptRoot/builder/patches.py" $Source
if ($LASTEXITCODE) { throw 'Could not integrate Vez into this Zed revision' }
$modules = & $python "$PSScriptRoot/builder/core.py" modules --with-source | ConvertFrom-Json
if ($LASTEXITCODE -or !$modules.PSObject.Properties.Name) { throw 'Could not load editor modules' }
$research = Join-Path $Source 'crates/zed/src/vez_research'
New-Item -ItemType Directory -Path $research -ErrorAction Stop | Out-Null
foreach ($entry in $modules.PSObject.Properties) {
    $rel = $entry.Name
    $file = $entry.Value
    if ($rel -cnotmatch '^crates/(?:[a-z_]+/src/(?:[a-z0-9_]+\.rs|chemical_names\.tsv)|zed/src/vez_research/[a-z_]+\.(?:py|tsv))$' -or
        $file -cnotmatch '^(?:src/(?:[a-z0-9_]+\.rs|chemical_names\.tsv)|tools/(?:research/)?[a-z_]+\.(?:py|tsv))$' -or
        [IO.Path]::GetFileName($rel) -cne [IO.Path]::GetFileName($file)) { throw "Invalid module $rel from $file" }
    if (Test-Path -LiteralPath "$Source/$rel") { throw "Upstream already has $rel" }
    [IO.File]::Copy("$PSScriptRoot/$file", "$Source/$rel")
}
Write-Host "Applied Typst and Markdown previews to $Source"
if ($env:OS -eq 'Windows_NT') {
    & "$PSScriptRoot\builder\DrawIcon.ps1" -IconPath "$Source\crates\zed\resources\windows\app-icon-dev.ico" -PngPath "$Source\crates\zed\resources\app-icon-dev.png"
}
