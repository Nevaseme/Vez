#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Run this from the installation directory. Registration is per user.
set -eu

usage() {
    echo 'Usage: register-desktop.sh [--install|--uninstall]' >&2
    exit 2
}
test "$#" -le 1 || usage
action=--install
if test "$#" -eq 1; then action=$1; fi
case "$action" in --install|--uninstall) ;; *) usage ;; esac

root=$(CDPATH= cd -P -- "$(dirname -- "$0")" && pwd)
case "$root" in
    *'\'*|*'"'*|*'$'*|*'`'*|*'
'*) echo 'Choose an installation path without shell escapes or newlines.' >&2; exit 2 ;;
esac
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
case "$data" in /*) ;; *) echo 'Expected an absolute XDG data directory' >&2; exit 2 ;; esac
base="$data/applications"
target="$base/io.github.Nevaseme.Vez.desktop"
refuse() {
    echo 'The desktop entry is linked, customized or owned by another installation.' >&2
    exit 1
}
test ! -L "$base" && test ! -L "$target" || refuse

# A path in Exec has field codes. Icon takes the literal path.
desktop_entry() {
    escaped=$(printf '%s' "$1" | sed 's/%/%%/g')
    cat <<EOF
[Desktop Entry]
Type=Application
Name=Vez
Comment=Edit Typst and Markdown and inspect PDFs
Exec="$escaped/bin/zed" %F
Icon=$1/share/vez/vez.png
Terminal=false
Categories=Office;TextEditor;
MimeType=text/markdown;application/pdf;text/x-typst;
StartupWMClass=io.github.Nevaseme.Vez
X-Vez-Launcher=true
EOF
}

if test -e "$target"; then
    test -f "$target" && test -O "$target" || refuse
    test "$(stat -c %s -- "$target")" -le 32768 || refuse
    # Reconstruct the old entry before re-registering a moved bundle. Never
    # execute, expand or follow a path read from an existing desktop file.
    old=$(sed -n 's|^Icon=\(/.*\)/share/vez/vez.png$|\1|p' "$target")
    test -n "$old" || refuse
    desktop_entry "$old" | cmp -s - "$target" || refuse
    if test "$action" = --uninstall; then
        test "$old" = "$root" || refuse
        rm -- "$target"
        printf 'Removed %s\n' "$target"
        exit 0
    fi
elif test "$action" = --uninstall; then
    exit 0
fi

test -x "$root/bin/zed"
test -f "$root/share/vez/desktop.json"
mkdir -p -- "$base"
temp=$(mktemp "$base/.vez.XXXXXXXX")
trap 'rm -f -- "$temp"' EXIT
desktop_entry "$root" > "$temp"
chmod 644 "$temp"
mv -fT -- "$temp" "$target"
printf 'Installed %s\n' "$target"
