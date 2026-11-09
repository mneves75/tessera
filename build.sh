#!/bin/zsh
# Builds Tessera and installs it as ~/Applications/Tessera.app.
#
#   ./build.sh            release build, install, print the path
#   ./build.sh --open     also launch the installed app
#   ./build.sh --debug    debug build
#
# Build products stay outside the repository, in ~/Library/Developer/Tessera.

set -euo pipefail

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

cd "$repo"

swift build -c "$configuration" --scratch-path "$scratch"
binary="$(swift build -c "$configuration" --scratch-path "$scratch" --show-bin-path)/Tessera"

short_version="0.1.0"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$binary" "$app/Contents/MacOS/Tessera"
sed -e "s/@@SHORT_VERSION@@/$short_version/" \
	-e "s/@@BUILD_NUMBER@@/$build_number/" \
	"$repo/Info.plist.in" > "$app/Contents/Info.plist"

printf 'APPL????' > "$app/Contents/PkgInfo"

# Resource forks and Finder info break codesign; the binary is unsigned until this point.
xattr -cr "$app"
if [[ -n "${TESSERA_SIGN_IDENTITY:-}" ]]; then
	codesign --force --sign "$TESSERA_SIGN_IDENTITY" "$app"
else
	codesign --force --sign - "$app"
fi

print "$app"

if (( open_after )); then
	open "$app"
fi
