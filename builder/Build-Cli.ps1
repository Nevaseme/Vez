# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param([switch]$Test)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$dest=if($Test){"$root\.build\editor-test"}else{"$root\out"}
New-Item -ItemType Directory -Force $dest | Out-Null
$target=if($env:CARGO_TARGET_DIR){[IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)}else{"$root\core\target"}
$flags=$env:CARGO_ENCODED_RUSTFLAGS
try {
    if(!$Test) {
        # Preserve spaces in paths. Keep local sources and user directories out of release binaries.
        $env:CARGO_ENCODED_RUSTFLAGS=@("--remap-path-prefix=$root=/vez","--remap-path-prefix=$env:USERPROFILE=/home/builder") -join [char]31
    }
    cargo build --release --locked --manifest-path "$root\core\Cargo.toml" --target-dir $target --bin vez
    if($LASTEXITCODE){throw 'Vez CLI build failed'}
    Copy-Item -LiteralPath "$target\release\vez.exe" -Destination $dest -Force
    if($Test) {
        cargo build --release --locked --manifest-path "$root\tests\portable\Cargo.toml" --target-dir $target --bin vez-pdf
        if($LASTEXITCODE){throw 'PDF worker build failed'}
        Copy-Item -LiteralPath "$target\release\vez-pdf.exe" -Destination $dest -Force
    }else{
        python -B "$PSScriptRoot\cli_notices.py" --out "$dest\cli-notices.zip"
        if($LASTEXITCODE){throw 'Could not collect CLI notices'}
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS=$flags
}
Get-Item -LiteralPath "$dest\vez.exe" | Select-Object Name,Length
