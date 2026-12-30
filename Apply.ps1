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
function Write-IfDifferent([string]$Name, [string]$Body) {
    $path = Join-Path $Source $Name
    if ((Test-Path -LiteralPath $path) -and [IO.File]::ReadAllText($path).Replace([string][char]13,'') -ceq $Body) { return }
    [IO.File]::WriteAllText($path,$Body,[Text.UTF8Encoding]::new($false))
}
$python = if (Get-Command python -ErrorAction Ignore) { 'python' } else { 'python3' }
& $python "$PSScriptRoot/builder/patches.py" $Source
if ($LASTEXITCODE) { throw 'Could not integrate Vez into this Zed revision' }
$modules = @(& $python "$PSScriptRoot/builder/core.py" modules)
if ($LASTEXITCODE -or !$modules.Count) { throw 'Could not load editor modules' }
$research = Join-Path $Source 'crates/zed/src/vez_research'
New-Item -ItemType Directory -Path $research -ErrorAction Stop | Out-Null
foreach ($rel in $modules) {
    if ($rel -cmatch '^crates/zed/src/vez_research/([a-z_]+\.(?:py|tsv))$') {
        $name = $Matches[1]
        $dir = if ($name -in @('rdkit_worker.py','writing.py')) { 'tools' } else { 'tools/research' }
        Write-IfDifferent $rel (Get-Content -LiteralPath "$PSScriptRoot/$dir/$name" -Raw)
        continue
    }
    if ($rel -cnotmatch '^crates/[a-z_]+/src/([a-z0-9_]+\.rs|chemical_names\.tsv)$') { throw "Invalid module $rel" }
    $name = $Matches[1]
    if (Test-Path -LiteralPath "$Source/$rel") { throw "Upstream already has $rel" }
    Write-IfDifferent $rel (Get-Content -LiteralPath "$PSScriptRoot/src/$name" -Raw)
}
Write-Host "Applied Typst and Markdown previews to $Source"
if ($env:OS -eq 'Windows_NT') {
    & "$PSScriptRoot\builder\DrawIcon.ps1" -IconPath "$Source\crates\zed\resources\windows\app-icon-dev.ico" -PngPath "$Source\crates\zed\resources\app-icon-dev.png"
}
