#!/bin/zsh
# Builds libtessera_ios_core.a for aarch64-apple-ios-sim and runs the TesseraIOS Xcode tests.
set -euo pipefail

repo="${0:A:h:h}"
cd "$repo"
source "$repo/tools/pinned_toolchain.zsh"

root="${TESSERA_BUILD_ROOT:-$HOME/Library/Developer/Tessera}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
ios_lib_dir="$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release"
derived_data="$root/ios-derived"

rustup run "$toolchain" cargo build --locked --release --target aarch64-apple-ios-sim -p tessera_ios_core

if command -v xcodegen >/dev/null 2>&1; then
	xcodegen generate --spec "$repo/ios/TesseraIOS/project.yml" --project "$repo/ios/TesseraIOS"
fi

destination="${TESSERA_IOS_DESTINATION:-platform=iOS Simulator,name=iPhone 18 Pro}"
xcodebuild \
	-project "$repo/ios/TesseraIOS/TesseraIOS.xcodeproj" \
	-scheme TesseraIOS \
	-configuration Debug \
	-sdk iphonesimulator \
	-destination "$destination" \
	-derivedDataPath "$derived_data" \
	TESSERA_IOS_LIB_DIR="$ios_lib_dir" \
	CODE_SIGNING_ALLOWED=NO \
	test
