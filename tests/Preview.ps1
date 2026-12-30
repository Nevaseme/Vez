# SPDX-License-Identifier: GPL-3.0-or-later
# Run the same rendering and source-matching code without linking a second Zed.
[CmdletBinding()]
param([ValidateRange(1,8)][int]$Jobs=3)
$ErrorActionPreference='Stop'
cargo test --lib --release --locked -j $Jobs --manifest-path "$PSScriptRoot/portable/Cargo.toml"
if($LASTEXITCODE){throw 'Preview regression tests failed'}
