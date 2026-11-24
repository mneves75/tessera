#!/bin/zsh
# Runs the Swift tests of the app extensions' pure code (apple/Tests/main.swift) with swiftc.
# The binary goes to a temporary folder outside the repository and is removed after.
set -euo pipefail
repo="${0:A:h:h}"
out="$(mktemp -d "${TMPDIR:-/tmp}/tessera-apple-tests.XXXXXX")"
trap 'rm -rf -- "$out"' EXIT
xcrun swiftc -module-name TesseraAppleTests -lxml2 \
	"$repo/apple/Tests/main.swift" \
	"$repo/apple/QuickLook/SessionPreview.swift" \
	"$repo/apple/Intents/Containing.swift" \
	-o "$out/tests"
"$out/tests" "$repo/Info.plist.in"
