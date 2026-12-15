#!/bin/zsh
# Builds Tessera's two app extensions into a bundle's Contents folder, with swiftc only:
#
#   tools/build_apple.sh <Tessera.app/Contents> <short version> <build number> <work folder> <text archive>
#
# - Contents/PlugIns/TesseraPreview.appex: the Quick Look preview of a saved session (MAC-QL-1).
# - Contents/Extensions/TesseraIntents.appex: the App Intents extension (MAC-INT-1/2), with the
#   Metadata.appintents that Xcode's appintentsmetadataprocessor extracts from swiftc's const
#   values, as an Xcode build would.
#
# Each extension is signed with its sandbox entitlements by build.sh's signing arguments, passed
# in TESSERA_SIGN_ARGS (one per line). Nothing is registered with Launch Services or PlugInKit.
set -euo pipefail

if (( $# != 5 )); then
	print -u2 "usage: $0 <Contents folder> <short version> <build number> <work folder> <text archive>"
	exit 2
fi
contents="$1" version="$2" build_number="$3" work="$4" text_archive="$5"
repo="${0:A:h:h}"
apple="$repo/apple"
sign_args=("${(@f)${TESSERA_SIGN_ARGS:---force
--sign
-}}")

target="$(uname -m)-apple-macos13.0"
sdk="$(xcrun --sdk macosx --show-sdk-path)"
toolchain="$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain"
xcode_build="$(xcodebuild -version | sed -n 's/^Build version //p')"
mkdir -p "$work"

plist() {
	sed -e "s/@@SHORT_VERSION@@/$version/" -e "s/@@BUILD_NUMBER@@/$build_number/" "$1" > "$2"
	plutil -lint -s "$2"
}

# MAC-QL-1.
preview="$contents/PlugIns/TesseraPreview.appex"
mkdir -p "$preview/Contents/MacOS"
plist "$apple/QuickLook/Info.plist.in" "$preview/Contents/Info.plist"
xcrun swiftc -O -parse-as-library -application-extension -module-name TesseraPreview \
	-target "$target" -sdk "$sdk" -framework QuickLookUI -lxml2 \
	-Xlinker -e -Xlinker _NSExtensionMain \
	"$apple/QuickLook/PreviewViewController.swift" "$apple/QuickLook/SessionPreview.swift" \
	-o "$preview/Contents/MacOS/TesseraPreview"
codesign "${sign_args[@]}" --entitlements "$apple/QuickLook/entitlements.plist" "$preview"

# MAC-INT-1/2: compile and link with const values, then extract the metadata.
intents="$contents/Extensions/TesseraIntents.appex"
mkdir -p "$intents/Contents/MacOS" "$intents/Contents/Resources"
plist "$apple/Intents/Info.plist.in" "$intents/Contents/Info.plist"
sources=("$apple/Intents/Intents.swift" "$apple/Intents/Containing.swift" "$apple/Intents/TextActions.swift")
print -rl -- "${sources[@]}" > "$work/intents-sources.txt"
print -r -- '["AppIntent","EntityQuery","AppEntity","TransientEntity","AppEnum","AppShortcutsProvider","AppIntentsPackage","DynamicOptionsProvider","AppExtension"]' \
	> "$work/intents-protocols.json"
xcrun swiftc -O -parse-as-library -application-extension -module-name TesseraIntents \
	-target "$target" -sdk "$sdk" -wmo \
	-import-objc-header "$apple/Intents/TextActions.h" \
	-emit-const-values-path "$work/TesseraIntents.swiftconstvalues" \
	-Xfrontend -const-gather-protocols-file -Xfrontend "$work/intents-protocols.json" \
	"${sources[@]}" "$text_archive" -lc++ -o "$intents/Contents/MacOS/TesseraIntents"
print -r -- "$work/TesseraIntents.swiftconstvalues" > "$work/intents-constvalues.txt"
"$toolchain/usr/bin/appintentsmetadataprocessor" --quiet-warnings \
	--output "$intents/Contents/Resources" --toolchain-dir "$toolchain" \
	--module-name TesseraIntents --sdk-root "$sdk" --xcode-version "$xcode_build" \
	--platform-family macOS --deployment-target 13.0 --target-triple "$target" \
	--source-file-list "$work/intents-sources.txt" \
	--swift-const-vals-list "$work/intents-constvalues.txt" >/dev/null 2>"$work/intents-metadata.log" ||
	{ cat "$work/intents-metadata.log" >&2; exit 1; }
[[ -f "$intents/Contents/Resources/Metadata.appintents/extract.actionsdata" ]] || {
	print -u2 "build_apple.sh: no App Intents metadata was written"
	exit 1
}
codesign "${sign_args[@]}" --entitlements "$apple/Intents/entitlements.plist" "$intents"
print "built $preview"
print "built $intents"
