# One disposable profile per run, including when an assertion fails.
function Invoke-VezFixture {
    param([ValidateSet('check','tools','desktop')][string]$Kind, [scriptblock]$Run)
    $root = [IO.Path]::GetFullPath((Join-Path (Split-Path $PSScriptRoot) '.build'))
    # Keep UI fixtures out of the source worktree so the editor does not
    # discover the build checkout's Git root or project configuration.
    if ($Kind -eq 'desktop') { $root = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) }
    $build = [IO.Directory]::CreateDirectory($root)
    if ($build.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked directory: $root" }
    $name = "$Kind-$([guid]::NewGuid().ToString('N'))"
    $scratch = (New-Item -ItemType Directory -Path (Join-Path $root $name)).FullName
    $before = @{}
    foreach ($var in Get-ChildItem Env:ZTM_*) { $before[$var.Name] = $var.Value }
    try {
        & $Run $scratch
    } finally {
        foreach ($var in Get-ChildItem Env:ZTM_*) {
            if (!$before.ContainsKey($var.Name)) {
                Remove-Item -LiteralPath "Env:$($var.Name)"
            }
        }
        foreach ($entry in $before.GetEnumerator()) {
            [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
        }
        if (Test-Path -LiteralPath $scratch) {
            $item = Get-Item -LiteralPath $scratch -Force
            if ($item.Parent.FullName -ne $root -or $item.Name -ne $name -or
                ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                ((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Unexpected test directory: $scratch"
            }
            Remove-Item -LiteralPath $item.FullName -Recurse -Force
        }
    }
}
