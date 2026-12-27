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

# The build root, the Cargo target folder and the binary about to be signed must be this user's
# alone: a folder another local user can write is a binary they can replace before codesign.
has_write_acl() {
	ls -Lde "$1" | sed 1d | grep -Eq ' allow .*(write|add_file|add_subdirectory|delete_child|delete)'
}
is_noowners_mountpoint() {
	local target="$1"
	[[ "$target" != "/" ]] || return 1
	[[ "$(stat -L -f '%d' "$target")" != "$(stat -L -f '%d' "${target:h}")" ]] || return 1
	mount | grep -Fq " on $target (" && mount | grep -F " on $target (" | grep -Eq '[(,] *noowners[,)]'
}
check_private_dir() {
	local original="$1" resolved cur owner mode
	if [[ -L "$original" ]]; then
		print -u2 "bundle.sh: $original is a symlink; refusing to build"
		exit 1
	fi
	resolved="${original:A}"
	read -r owner mode <<<"$(stat -L -f '%u %Mp%Lp' "$resolved")"
	if [[ "$owner" != "$UID" ]] || (( 8#$mode & 8#022 )) || has_write_acl "$resolved"; then
		print -u2 "bundle.sh: $original ($resolved) is owned by another user or writable by others; refusing to build"
		exit 1
	fi
	cur="${resolved:h}"
	while true; do
		read -r owner mode <<<"$(stat -L -f '%u %Mp%Lp' "$cur")"
		if [[ "$owner" != "$UID" && "$owner" != "0" ]]; then
			print -u2 "bundle.sh: ancestor $cur of $original is owned by another user; refusing to build"
			exit 1
		fi
		if (( (8#$mode & 8#022) && !(8#$mode & 8#1000) )) && ! is_noowners_mountpoint "$cur"; then
			print -u2 "bundle.sh: ancestor $cur of $original is writable by others; refusing to build"
			exit 1
		fi
		if has_write_acl "$cur"; then
			print -u2 "bundle.sh: ancestor $cur of $original grants write or delete via ACL; refusing to build"
			exit 1
		fi
		[[ "$cur" == "/" ]] && break
		cur="${cur:h}"
	done
}
check_private_file() {
	local target="$1" owner mode
	if [[ -L "$target" || ! -f "$target" ]]; then
		print -u2 "bundle.sh: $target is missing or not a regular file; refusing to build"
		exit 1
	fi
	read -r owner mode <<<"$(stat -f '%u %Mp%Lp' "$target")"
	if [[ "$owner" != "$UID" ]] || (( 8#$mode & 8#022 )) || has_write_acl "$target"; then
		print -u2 "bundle.sh: $target is owned by another user or writable by others; refusing to build"
		exit 1
	fi
}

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
if [[ -e "$root" || -L "$root" ]]; then
	check_private_dir "$root"
fi
if [[ -e "$CARGO_TARGET_DIR" || -L "$CARGO_TARGET_DIR" ]]; then
	check_private_dir "$CARGO_TARGET_DIR"
fi
if [[ -e "$CARGO_TARGET_DIR/release" || -L "$CARGO_TARGET_DIR/release" ]]; then
	check_private_dir "$CARGO_TARGET_DIR/release"
	for sub in deps build incremental .fingerprint examples; do
		if [[ -e "$CARGO_TARGET_DIR/release/$sub" || -L "$CARGO_TARGET_DIR/release/$sub" ]]; then
			check_private_dir "$CARGO_TARGET_DIR/release/$sub"
		fi
	done
fi
mkdir -p "$root/app" "$CARGO_TARGET_DIR"
check_private_dir "$root"
root="${root:A}"
app_dir="$root/app"
check_private_dir "$app_dir"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:A}"
check_private_dir "$CARGO_TARGET_DIR"
source "$repo/tools/pinned_toolchain.zsh"
cd "$repo"

name="Agents Notes.app"
built="$app_dir/$name"
staging="" incoming=""
cleanup() {
	local folder
	for folder in "$staging" "$incoming"; do
		[[ -n "$folder" ]] && rm -rf -- "$folder"
	done
	return 0
}
trap cleanup EXIT INT TERM
staging="$(mktemp -d "$app_dir/.AgentNotes.app.building.XXXXXX")"
chmod 755 "$staging"
mkdir -p "$staging/Contents/MacOS" "$staging/Contents/Resources"

rustup run "$toolchain" cargo build --locked --release -p agentnotes
check_private_dir "$CARGO_TARGET_DIR/release"
for sub in deps build incremental .fingerprint examples; do
	if [[ -e "$CARGO_TARGET_DIR/release/$sub" || -L "$CARGO_TARGET_DIR/release/$sub" ]]; then
		check_private_dir "$CARGO_TARGET_DIR/release/$sub"
	fi
done
check_private_file "$CARGO_TARGET_DIR/release/agentnotes"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
# CFBundleShortVersionString must be up to three period-separated integers (strip any -beta.N suffix).
short_version="${version%%-*}"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

# Fonts, themes and keymaps are embedded in the binary through Zed's assets.
cp "$CARGO_TARGET_DIR/release/agentnotes" "$staging/Contents/MacOS/AgentNotes"
sed -e "s/@@SHORT_VERSION@@/$short_version/" -e "s/@@BUILD_NUMBER@@/$build_number/" \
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
	if [[ -L "$HOME/Applications" || ( -e "$HOME/Applications" && ! -d "$HOME/Applications" ) ]]; then
		print -u2 "bundle.sh: $HOME/Applications is a symlink or not a directory; refusing to install"
		exit 1
	fi
	if [[ ! -e "$HOME/Applications" ]]; then
		check_private_dir "$HOME"
		mkdir -p "$HOME/Applications"
	fi
	check_private_dir "$HOME/Applications"
	# A failed step never deletes or damages the installed app: the old bundle stays aside until the
	# new one is in place, and comes back if the move fails.
	installed="$HOME/Applications/$name"
	previous="$HOME/Applications/.AgentNotes.app.previous"
	if [[ ! -e "$installed" && -e "$previous" ]]; then
		mv "$previous" "$installed"
	elif [[ -e "$previous" ]]; then
		rm -rf -- "$previous"
	fi
	incoming="$(mktemp -d "$HOME/Applications/.AgentNotes.app.incoming.XXXXXX")"
	chmod 755 "$incoming"
	ditto "$built" "$incoming"
	if [[ -e "$installed" ]]; then
		mv "$installed" "$previous"
	fi
	if ! mv "$incoming" "$installed"; then
		[[ -e "$previous" ]] && mv "$previous" "$installed"
		print -u2 "bundle.sh: cannot move the new bundle into place"
		exit 1
	fi
	incoming=""
	rm -rf -- "$previous"
	print "installed $installed"
fi
