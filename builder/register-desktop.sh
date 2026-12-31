#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Run this from the final installation directory. Registration is per user.
set -eu
root=$(CDPATH= cd -P "$(dirname "$0")" && pwd)
test -x "$root/bin/zed"
test -f "$root/share/vez/desktop.json"
case "$root" in
    *'\'*|*'"'*|*'$'*|*'`'*|*'
'*) echo 'Choose an installation path without shell escapes or newlines.' >&2; exit 2 ;;
esac
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
case "$data" in /*) ;; *) echo 'Expected an absolute XDG data directory' >&2; exit 2 ;; esac
base="$data/applications"
mkdir -p "$base"
target="$base/io.github.Nevaseme.Vez.desktop"
if test -L "$target" || { test -e "$target" && ! grep -qx 'X-Vez-Launcher=true' "$target"; }; then
    echo 'A different desktop entry already exists.' >&2
    exit 1
fi
temp=$(mktemp "$base/.vez.XXXXXXXX")
trap 'rm -f -- "$temp"' EXIT
escaped=$(printf '%s' "$root" | sed 's/%/%%/g')
cat > "$temp" <<EOF
[Desktop Entry]
Type=Application
Name=Vez
Comment=Edit Typst and Markdown and inspect PDFs
Exec="$escaped/bin/zed" %F
Icon=$root/share/vez/vez.png
Terminal=false
Categories=Office;TextEditor;
MimeType=text/markdown;application/pdf;text/x-typst;
StartupWMClass=io.github.Nevaseme.Vez
X-Vez-Launcher=true
EOF
chmod 644 "$temp"
mv -fT -- "$temp" "$target"
printf 'Installed %s\n' "$target"
