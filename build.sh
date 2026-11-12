#!/bin/zsh
# Builds Tessera and installs it as ~/Applications/Tessera.app.
#
#   ./build.sh            release build, install, print the path
#   ./build.sh --open     also launch the installed app
#   ./build.sh --debug    debug build
#   ./build.sh --print-sign-args
#                         print the codesign arguments for this environment, one per line, and
#                         build nothing
#
# TESSERA_SIGN_IDENTITY names a signing identity; with it the bundle gets the hardened runtime and
# a secure timestamp (ADR 0010). Without it the signature is ad hoc.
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
print_sign_args=0

for argument in "$@"; do
	case "$argument" in
		--debug) configuration="debug" ;;
		--open) open_after=1 ;;
		--print-sign-args) print_sign_args=1 ;;
		-h|--help)
			print -u2 "usage: $0 [--debug] [--open] [--print-sign-args]"
			exit 0
			;;
		*)
			print -u2 "usage: $0 [--debug] [--open] [--print-sign-args]"
			exit 2
			;;
	esac
done

# The one place the signing arguments are decided: the real signing and the dry run both use it.
if [[ -n "${TESSERA_SIGN_IDENTITY:-}" ]]; then
	sign_args=(--force --sign "$TESSERA_SIGN_IDENTITY" --options runtime --timestamp)
else
	sign_args=(--force --sign -)
fi

if (( print_sign_args )); then
	print -rl -- "${sign_args[@]}"
	exit 0
fi

repo="${0:A:h}"
scratch="$HOME/Library/Developer/Tessera/build"
app="$HOME/Applications/Tessera.app"
resources="$repo/Sources/NppEngine/scintilla/cocoa/res"

cd "$repo"

swift build -c "$configuration" --scratch-path "$scratch"
binary="$(swift build -c "$configuration" --scratch-path "$scratch" --show-bin-path)/Tessera"

short_version="0.2.1"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

# Assemble and sign the new bundle beside the destination and move it into place only when every
# step succeeded: a failed build must never delete or damage the installed app. The staging folder
# is on the destination's volume, so the final move is a rename.
staging="$HOME/Applications/.Tessera.app.building.$$"
previous="$HOME/Applications/.Tessera.app.previous"

# A run killed between the two renames below leaves the old bundle here and no installed app; put it
# back before this run can overwrite it. The name carries no PID, so the next run finds it.
if [[ ! -e "$app" && -e "$previous" ]]; then
	mv "$previous" "$app"
fi

# Whatever ends this run, the staging folder goes and the old bundle comes back if it is missing.
cleanup() {
	rm -rf -- "$staging"
	if [[ ! -e "$app" && -e "$previous" ]]; then
		mv "$previous" "$app"
	fi
}
trap cleanup EXIT INT TERM
rm -rf -- "$staging"
mkdir -p "$staging/Contents/MacOS" "$staging/Contents/Resources"
cp "$binary" "$staging/Contents/MacOS/Tessera"
sed -e "s/@@SHORT_VERSION@@/$short_version/" \
	-e "s/@@BUILD_NUMBER@@/$build_number/" \
	"$repo/Info.plist.in" > "$staging/Contents/Info.plist"

printf 'APPL????' > "$staging/Contents/PkgInfo"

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
	tiffutil -cathidpicheck "$source_1x" "$source_2x" -out "$staging/Contents/Resources/$name.tiff" > /dev/null
done

# Notepad++'s language and style models, which the app reads from its resources (ADR 0009): the
# languages file and the light and dark styles files, pristine copies hashed in upstream.lock.
models="$repo/Sources/NppCore/upstream/models"
for name in langs.model.xml stylers.model.xml DarkModeDefault.xml; do
	if [[ ! -f "$models/$name" ]]; then
		print -u2 "build.sh: missing model file $name"
		exit 1
	fi
	cp "$models/$name" "$staging/Contents/Resources/$name"
done

# Resource forks and Finder info break codesign; the binary is unsigned until this point.
xattr -cr "$staging"
codesign "${sign_args[@]}" "$staging"
codesign --verify --strict "$staging"

# Everything succeeded: swap the new bundle in, keeping the old one until the move is done. A failed
# move here leaves the old bundle in `$previous`, which `cleanup` puts back.
if [[ -e "$app" ]]; then
	if ! mv "$app" "$previous"; then
		print -u2 "build.sh: cannot move the installed app aside"
		exit 1
	fi
fi
if ! mv "$staging" "$app"; then
	print -u2 "build.sh: cannot move the new bundle into place"
	exit 1
fi
rm -rf -- "$previous"

print "$app"

if (( open_after )); then
	open "$app"
fi
