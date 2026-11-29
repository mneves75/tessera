#!/bin/zsh
# Builds Agents Notes.app under the build root, and optionally installs it.
#
#   crates/agentnotes/bundle.sh            release build; the bundle is $root/app/Agents Notes.app
#   crates/agentnotes/bundle.sh --install  also replace ~/Applications/Agents Notes.app with it
#
# AGENTNOTES_BUILD_ROOT names the build root; it defaults to ~/Library/Developer/AgentNotes.
# CARGO_TARGET_DIR can point at an existing Cargo cache. The signature is ad hoc.
set -euo pipefail

if [[ -z "${HOME:-}" || ! -d "$HOME" ]]; then
	print -u2 "bundle.sh: HOME is unset, empty or not a directory; refusing to build"
	exit 1
fi

install=0
for argument in "$@"; do
	case "$argument" in
		--install) install=1 ;;
		*)
			print -u2 "usage: $0 [--install]"
			exit 2
			;;
	esac
done

crate="${0:A:h}"
repo="${crate:h:h}"
root="${AGENTNOTES_BUILD_ROOT:-$HOME/Library/Developer/AgentNotes}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
source "$repo/tools/pinned_toolchain.zsh"
cd "$repo"

name="Agents Notes.app"
built="$root/app/$name"
staging="$root/app/.AgentNotes.app.building.$$"
cleanup() { rm -rf -- "$staging"; }
trap cleanup EXIT INT TERM
mkdir -p "$staging/Contents/MacOS" "$staging/Contents/Resources"

rustup run "$toolchain" cargo build --locked --release -p agentnotes
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

# Fonts, themes and keymaps are embedded in the binary through Zed's assets.
cp "$CARGO_TARGET_DIR/release/agentnotes" "$staging/Contents/MacOS/AgentNotes"
sed -e "s/@@SHORT_VERSION@@/$version/" -e "s/@@BUILD_NUMBER@@/$build_number/" \
	"$crate/Info.plist.in" > "$staging/Contents/Info.plist"
plutil -lint -s "$staging/Contents/Info.plist"
printf 'APPL????' > "$staging/Contents/PkgInfo"
# Resource forks and Finder info break codesign.
xattr -cr "$staging"
codesign --force --sign - "$staging"
codesign --verify --deep --strict "$staging"
mkdir -p "$root/app"
rm -rf -- "$built"
mv "$staging" "$built"
print "built $built"

if (( install )); then
	# A failed step never deletes or damages the installed app: the old bundle stays aside until the
	# new one is in place, and comes back if the move fails.
	installed="$HOME/Applications/$name"
	previous="$HOME/Applications/.AgentNotes.app.previous"
	if [[ ! -e "$installed" && -e "$previous" ]]; then
		mv "$previous" "$installed"
	elif [[ -e "$previous" ]]; then
		rm -rf -- "$previous"
	fi
	incoming="$HOME/Applications/.AgentNotes.app.incoming.$$"
	mkdir -p "$HOME/Applications"
	ditto "$built" "$incoming"
	if [[ -e "$installed" ]]; then
		mv "$installed" "$previous"
	fi
	if ! mv "$incoming" "$installed"; then
		[[ -e "$previous" ]] && mv "$previous" "$installed"
		print -u2 "bundle.sh: cannot move the new bundle into place"
		exit 1
	fi
	rm -rf -- "$previous"
	print "installed $installed"
fi
