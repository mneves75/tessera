#!/bin/zsh
# Builds Tessera.app under the build root, and optionally installs it.
#
#   ./build.sh            release build; the bundle is $root/app/Tessera.app
#   ./build.sh --debug    debug build
#   ./build.sh --install  also replace ~/Applications/Tessera.app with the new bundle
#   ./build.sh --open     also launch the bundle (the installed one with --install)
#   ./build.sh --print-sign-args
#                         print the codesign arguments for this environment and build nothing
#
# TESSERA_SIGN_IDENTITY names a signing identity; with it the bundle gets the hardened runtime and a
# secure timestamp (ADR 0010). Without it the signature is ad hoc.
# TESSERA_BUILD_ROOT names the build root; it defaults to ~/Library/Developer/Tessera.
# CARGO_TARGET_DIR can point at an existing Cargo cache when the bundle needs a separate root.
set -euo pipefail

if [[ -z "${HOME:-}" || ! -d "$HOME" ]]; then
	print -u2 "build.sh: HOME is unset, empty or not a directory; refusing to build"
	exit 1
fi

profile="release"
install=0
open_after=0
print_sign_args=0
for argument in "$@"; do
	case "$argument" in
		--debug) profile="debug" ;;
		--install) install=1 ;;
		--open) open_after=1 ;;
		--print-sign-args) print_sign_args=1 ;;
		*)
			print -u2 "usage: $0 [--debug] [--install] [--open] [--print-sign-args]"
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
cd "$repo"
root="${TESSERA_BUILD_ROOT:-$HOME/Library/Developer/Tessera}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
# Another account that could write a folder this script builds or signs in (or replace an ancestor
# or pre-existing Cargo profile artifact) could swap what gets signed. Each folder must resolve to
# a path owned by this user, writable by nobody else, with no write ACL, and with no non-sticky
# ancestor writable by another account. A volume mounted with ownership ignored (`noowners`) shows
# every file as the reader's and macOS mounts its root 0775: an accepted residual
# (docs/specs/audit-0.6.0/spec.md).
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
		print -u2 "build.sh: $original is a symlink; refusing to build"
		exit 1
	fi
	resolved="${original:A}"
	read -r owner mode <<<"$(stat -L -f '%u %Mp%Lp' "$resolved")"
	if [[ "$owner" != "$UID" ]] || (( 8#$mode & 8#022 )) || has_write_acl "$resolved"; then
		print -u2 "build.sh: $original ($resolved) is owned by another user or writable by others; refusing to build"
		exit 1
	fi
	cur="${resolved:h}"
	while true; do
		read -r owner mode <<<"$(stat -L -f '%u %Mp%Lp' "$cur")"
		if [[ "$owner" != "$UID" && "$owner" != "0" ]]; then
			print -u2 "build.sh: ancestor $cur of $original is owned by another user; refusing to build"
			exit 1
		fi
		if (( (8#$mode & 8#022) && !(8#$mode & 8#1000) )) && ! is_noowners_mountpoint "$cur"; then
			print -u2 "build.sh: ancestor $cur of $original is writable by others; refusing to build"
			exit 1
		fi
		if has_write_acl "$cur"; then
			print -u2 "build.sh: ancestor $cur of $original grants write or delete via ACL; refusing to build"
			exit 1
		fi
		[[ "$cur" == "/" ]] && break
		cur="${cur:h}"
	done
}
check_private_file() {
	local target="$1" owner mode
	if [[ -L "$target" || ! -f "$target" ]]; then
		print -u2 "build.sh: $target is missing or not a regular file; refusing to build"
		exit 1
	fi
	read -r owner mode <<<"$(stat -f '%u %Mp%Lp' "$target")"
	if [[ "$owner" != "$UID" ]] || (( 8#$mode & 8#022 )) || has_write_acl "$target"; then
		print -u2 "build.sh: $target is owned by another user or writable by others; refusing to build"
		exit 1
	fi
}
if [[ -e "$root" || -L "$root" ]]; then
	check_private_dir "$root"
fi
if [[ -e "$CARGO_TARGET_DIR" || -L "$CARGO_TARGET_DIR" ]]; then
	check_private_dir "$CARGO_TARGET_DIR"
fi
if [[ -e "$CARGO_TARGET_DIR/$profile" || -L "$CARGO_TARGET_DIR/$profile" ]]; then
	check_private_dir "$CARGO_TARGET_DIR/$profile"
fi
mkdir -p "$root/app" "$root/apple" "$CARGO_TARGET_DIR/$profile"
check_private_dir "$root"
root="${root:A}"
app_dir="$root/app"
apple_dir="$root/apple"
check_private_dir "$app_dir"
check_private_dir "$apple_dir"
check_private_dir "$CARGO_TARGET_DIR"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:A}"
profile_dir="$CARGO_TARGET_DIR/$profile"
check_private_dir "$profile_dir"
for sub in deps build incremental .fingerprint examples; do
	if [[ -e "$profile_dir/$sub" || -L "$profile_dir/$sub" ]]; then
		check_private_dir "$profile_dir/$sub"
	fi
done
source "$repo/tools/pinned_toolchain.zsh"

# Write the main app's metadata beside the bundle it will accompany. Link the matching Swift
# object only for this bundle build, leaving ordinary Cargo builds and tests independent of it.
built="$app_dir/Tessera.app"
staging="" main_intents_work="" apple_work="" incoming=""
cleanup() {
	local folder
	for folder in "$staging" "$main_intents_work" "$apple_work" "$incoming"; do
		[[ -n "$folder" ]] && rm -rf -- "$folder"
	done
	return 0
}
trap cleanup EXIT INT TERM
# Created fresh and exclusively, so no folder or file placed in advance can end up in the bundle.
staging="$(mktemp -d "$app_dir/.Tessera.app.building.XXXXXX")"
chmod 755 "$staging"
main_intents_work="$(mktemp -d "$apple_dir/main-intents.XXXXXX")"
apple_work="$(mktemp -d "$apple_dir/extensions.XXXXXX")"
mkdir -p "$staging/Contents/MacOS" "$staging/Contents/Resources/Fonts"
"$repo/tools/build_front_document_intents.sh" "$main_intents_work" "$staging/Contents/Resources"
(
	# Cargo tracks both the link path and its mtime. Publish immutable objects
	# beside their temporary directory without replacing a prior publication.
	fresh="$main_intents_work/TesseraFrontDocumentIntents.o"
	digest="$(shasum -a 256 < "$fresh")"
	object="$apple_dir/front-intents-${digest%% *}.o"
	if [[ ! -e "$object" && ! -L "$object" ]]; then
		ln -h "$fresh" "$object" || [[ -f "$object" ]]
	fi
	check_private_file "$object"
	cmp -s "$fresh" "$object" || {
		print -u2 "build.sh: mismatched App Intents object at $object. Move it aside before rebuilding."
		exit 1
	}
	export TESSERA_FRONT_INTENTS_OBJECT="$object"
	export TESSERA_FRONT_INTENTS_SWIFT_LIB="$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx"
	cargo_profile=()
	if [[ "$profile" == "release" ]]; then
		cargo_profile=(--release)
	fi
	rustup run "$toolchain" cargo build --locked "${cargo_profile[@]}" -p tessera -p tessera_cli -p shortcuts_text
)
binary="$CARGO_TARGET_DIR/$profile/tessera"
for artifact in "$binary" "$CARGO_TARGET_DIR/$profile/tessera-cli" "$CARGO_TARGET_DIR/$profile/libshortcuts_text.a"; do
	check_private_file "$artifact"
done
host="$(rustc -vV | sed -n 's/^host: //p')"
zed_assets_manifest="$(rustup run "$toolchain" cargo metadata --locked --offline --format-version 1 --filter-platform "$host" |
	python3 -I -c '
import json
import sys

packages = json.load(sys.stdin)["packages"]
for package in packages:
    source = package["source"] or ""
    if package["name"] == "assets" and source.startswith("git+https://github.com/zed-industries/zed?"):
        print(package["manifest_path"])
        break
else:
    sys.exit("build.sh: the pinned Zed assets package is missing")
')"
lilex="${zed_assets_manifest:h:h:h}/assets/fonts/lilex"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
# CFBundleShortVersionString must be up to three period-separated integers (strip any -beta.N suffix).
short_version="${version%%-*}"
build_number="$(git rev-list --count HEAD 2>/dev/null || print 1)"

cp "$binary" "$staging/Contents/MacOS/Tessera"
# GPUI embeds Lilex for drawing. AppKit discovers the same faces through ATSApplicationFontsPath.
cp "$lilex"/Lilex-{Regular,Bold,Italic,BoldItalic}.ttf "$lilex/OFL.txt" "$staging/Contents/Resources/Fonts/"
# The agent CLI (ADR 0021) and its man page; Tessera › Install Command Line Tool… links it as
# `tessera` where the user picks (MAC-CLI-1).
cp "$CARGO_TARGET_DIR/$profile/tessera-cli" "$staging/Contents/MacOS/tessera-cli"
cp crates/tessera_cli/tessera.1 "$staging/Contents/Resources/tessera.1"
# Liquid Glass app icon (macOS 26/27 Assets.car + AppIcon.icns fallback for macOS 12–15).
xcrun actool "$repo/apple/AppIcon.icon" \
	--compile "$staging/Contents/Resources" \
	--output-format human-readable-text \
	--app-icon AppIcon \
	--include-all-app-icons \
	--enable-on-demand-resources NO \
	--development-region en \
	--target-device mac \
	--minimum-deployment-target 12.0 \
	--platform macosx \
	--output-partial-info-plist "$main_intents_work/icon-info.plist" >/dev/null
sed -e "s/@@SHORT_VERSION@@/$short_version/" -e "s/@@BUILD_NUMBER@@/$build_number/" \
	Info.plist.in > "$staging/Contents/Info.plist"
printf 'APPL????' > "$staging/Contents/PkgInfo"
# Register BCP-47 .lproj stubs for shipped localizations so macOS knows supported UI languages
# (App menu items / VoiceOver); L10N-LOAD-1 keeps English default when nativeLang.xml is absent.
bundle_lproj_codes=(
	ab af sq ar an oc-aranes az eu be bn bs pt-BR br bg ca zh-Hans co hr cs da nl en eo et ext fa fi fr
	fur gl ka de el gu he hi yue hu id ga it ja kab kn kk ko ku ky lv lij lt lb mk ms ml mr mn ne nb
	nn oc pl pt-PT pa ro ru sgs sc sr-Latn sr-Cyrl si sk sl es es-AR sv tl zh-Hant tg-Cyrl ta tt te th
	tr uk ur ug uz-Latn uz-Cyrl vec vi cy zu
)
for lang in "${bundle_lproj_codes[@]}"; do
	mkdir -p "$staging/Contents/Resources/${lang}.lproj"
	printf 'CFBundleDisplayName = "Tessera";\nCFBundleName = "Tessera";\n' \
		> "$staging/Contents/Resources/${lang}.lproj/InfoPlist.strings"
done
# Resource forks and Finder info break codesign.
xattr -cr "$staging"
# The Quick Look preview and the App Intents extension (MAC-QL-1, MAC-INT-1/2), built with swiftc
# and signed with their sandbox entitlements; nothing registers them here.
TESSERA_SIGN_ARGS="${(F)sign_args}" "$repo/tools/build_apple.sh" "$staging/Contents" \
	"$short_version" "$build_number" "$apple_work" "$CARGO_TARGET_DIR/$profile/libshortcuts_text.a"
# A nested executable is signed before the bundle that seals it.
codesign "${sign_args[@]}" "$staging/Contents/MacOS/tessera-cli"
codesign "${sign_args[@]}" "$staging"
codesign --verify --deep --strict "$staging"
python3 -I "$repo/tools/check_bundle.py" "$staging"
rm -rf -- "$built"
mv "$staging" "$built"
print "built $built"
# The release binary ships stripped; its debug symbols stay in the build folder, matched by UUID.
if [[ -d "$binary.dSYM" ]]; then
	print "symbols $binary.dSYM ($(dwarfdump --uuid "$binary.dSYM" | awk '{print $2}'))"
fi
app="$built"

if (( install )); then
	if [[ -L "$HOME/Applications" || ( -e "$HOME/Applications" && ! -d "$HOME/Applications" ) ]]; then
		print -u2 "build.sh: $HOME/Applications is a symlink or not a directory; refusing to install"
		exit 1
	fi
	if [[ ! -e "$HOME/Applications" ]]; then
		check_private_dir "$HOME"
		mkdir -p "$HOME/Applications"
	fi
	check_private_dir "$HOME/Applications"
	# A failed step never deletes or damages the installed app: the old bundle stays aside until the
	# new one is in place, and comes back if the move fails.
	installed="$HOME/Applications/Tessera.app"
	previous="$HOME/Applications/.Tessera.app.previous"
	if [[ ! -e "$installed" && -e "$previous" ]]; then
		mv "$previous" "$installed"
	elif [[ -e "$previous" ]]; then
		# A leftover from an interrupted install: the installed app is newer, and `mv` into an
		# existing folder would nest the bundle inside it and break the rollback below.
		rm -rf -- "$previous"
	fi
	incoming="$(mktemp -d "$HOME/Applications/.Tessera.app.incoming.XXXXXX")"
	chmod 755 "$incoming"
	ditto "$built" "$incoming"
	if [[ -e "$installed" ]]; then
		mv "$installed" "$previous"
	fi
	if ! mv "$incoming" "$installed"; then
		[[ -e "$previous" ]] && mv "$previous" "$installed"
		print -u2 "build.sh: cannot move the new bundle into place"
		exit 1
	fi
	incoming=""
	rm -rf -- "$previous"
	print "installed $installed"
	app="$installed"
fi

if (( open_after )); then
	open "$app"
fi
