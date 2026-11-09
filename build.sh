#!/bin/zsh
# Builds Tessera and installs it as ~/Applications/Tessera.app.
#
#   ./build.sh            release build, install, print the path
#   ./build.sh --open     also launch the installed app
#   ./build.sh --debug    debug build
#
# Build products stay outside the repository, in ~/Library/Developer/Tessera.

set -euo pipefail

# HOME decides where the app and the build products go; refuse to guess. zsh restores HOME from
# the password database when it is unset, so the directory check is what catches that case too.
if [[ -z "${HOME:-}" || ! -d "$HOME" ]]; then
	print -u2 "build.sh: HOME is unset, empty or not a directory; refusing to build or install"
	exit 1
fi

configuration="release"
open_after=0

for argument in "$@"; do
	case "$argument" in
		--debug) configuration="debug" ;;
		--open) open_after=1 ;;
		-h|--help)
			print -u2 "usage: $0 [--debug] [--open]"
			exit 0
			;;
		*)
			print -u2 "usage: $0 [--debug] [--open]"
			exit 2
			;;
	esac
done

repo="${0:A:h}"
scratch="$HOME/Library/Developer/Tessera/build"
app="$HOME/Applications/Tessera.app"
resources="$repo/Sources/NppEngine/scintilla/cocoa/res"

cd "$repo"

swift build -c "$configuration" --scratch-path "$scratch"
binary="$(swift build -c "$configuration" --scratch-path "$scratch" --show-bin-path)/Tessera"

short_version="0.1.0"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/Tessera"
sed -e "s/@@SHORT_VERSION@@/$short_version/" \
	-e "s/@@BUILD_NUMBER@@/$build_number/" \
	"$repo/Info.plist.in" > "$app/Contents/Info.plist"

printf 'APPL????' > "$app/Contents/PkgInfo"

# Scintilla's Cocoa layer loads its cursors and the InfoBar background as .tiff from the main
# bundle (ScintillaView.mm:1254/1263, InfoBar.mm:85); upstream ships them as PNG art, so pack each
# pair into one hidpi-aware TIFF.
for name in mac_cursor_busy mac_cursor_flipped info_bar_bg; do
	source_1x="$resources/$name.png"
	source_2x="$resources/$name@2x.png"
	if [[ ! -f "$source_1x" || ! -f "$source_2x" ]]; then
		print -u2 "build.sh: missing resource art for $name"
		exit 1
	fi
	tiffutil -cathidpicheck "$source_1x" "$source_2x" -out "$app/Contents/Resources/$name.tiff" > /dev/null
done

# Resource forks and Finder info break codesign; the binary is unsigned until this point.
xattr -cr "$app"
if [[ -n "${TESSERA_SIGN_IDENTITY:-}" ]]; then
	codesign --force --sign "$TESSERA_SIGN_IDENTITY" "$app"
else
	codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"

print "$app"

if (( open_after )); then
	open "$app"
fi
