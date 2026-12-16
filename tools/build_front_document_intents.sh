#!/bin/zsh
# Builds the Swift object and metadata for the main app's front-document intents.
set -euo pipefail

if (( $# != 2 )); then
	print -u2 "usage: $0 <work folder> <app resources>"
	exit 2
fi
work="${1:a}" resources="${2:a}"
repo="${0:A:h:h}"
swift_source="$repo/apple/FrontDocumentIntents/FrontDocumentIntents.swift"
module=TesseraFrontDocumentIntents
target="$(uname -m)-apple-macos12.0"
sdk="$(xcrun --sdk macosx --show-sdk-path)"
toolchain="$(xcode-select -p)/Toolchains/XcodeDefault.xctoolchain"
xcode_build="$(xcodebuild -version | sed -n 's/^Build version //p')"
mkdir -p "$work" "$resources"

print -rl -- "$swift_source" > "$work/sources.txt"
print -rl -- "$work/$module.swiftconstvalues" > "$work/constvalues.txt"
print -r -- '["AppIntent","AppEnum"]' > "$work/protocols.json"
# Swift embeds a module hash that includes output paths. Keep the temporary
# directory out of the arguments while compiling each bundle in isolation.
cd "$work"
xcrun swiftc -O -wmo -parse-as-library -swift-version 6 -strict-concurrency=complete \
	-module-name "$module" -target "$target" -sdk "$sdk" -emit-object \
	-import-objc-header "$repo/apple/FrontDocumentIntents/FrontDocumentIntents.h" \
	-emit-const-values-path "$module.swiftconstvalues" \
	-Xfrontend -const-gather-protocols-file -Xfrontend protocols.json \
	"$swift_source" -o "$module.o"
"$toolchain/usr/bin/appintentsmetadataprocessor" --quiet-warnings \
	--output "$resources" --toolchain-dir "$toolchain" --module-name "$module" \
	--sdk-root "$sdk" --xcode-version "$xcode_build" --platform-family macOS \
	--deployment-target 12.0 --target-triple "$target" --source-file-list "$work/sources.txt" \
	--swift-const-vals-list "$work/constvalues.txt" > /dev/null 2> "$work/metadata.log" ||
	{ cat "$work/metadata.log" >&2; exit 1; }
[[ -f "$resources/Metadata.appintents/extract.actionsdata" ]] || {
	print -u2 "build_front_document_intents.sh: no main App Intents metadata was written"
	exit 1
}
