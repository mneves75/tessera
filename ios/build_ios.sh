#!/bin/zsh
# Builds libtessera_ios_core.a for iOS Simulator and/or iOS device targets and verifies TesseraIOS.
# Usage: ./ios/build_ios.sh [--simulator] [--device] [--all]
set -euo pipefail

repo="${0:A:h:h}"
cd "$repo"
source "$repo/tools/pinned_toolchain.zsh"

run_sim=0
run_device=0
if (( $# == 0 )); then
	run_sim=1
else
	for arg in "$@"; do
		case "$arg" in
			--simulator) run_sim=1 ;;
			--device) run_device=1 ;;
			--all) run_sim=1; run_device=1 ;;
			*)
				echo "Unknown option: $arg (expected --simulator, --device, or --all)" >&2
				exit 2
				;;
		esac
	done
fi

root="${TESSERA_BUILD_ROOT:-$HOME/Library/Developer/Tessera}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
sim_lib_dir="$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release"
device_lib_dir="$CARGO_TARGET_DIR/aarch64-apple-ios/release"
derived_data="$root/ios-derived"

if (( run_sim == 1 )); then
	rustup run "$toolchain" cargo build --locked --release --target aarch64-apple-ios-sim -p tessera_ios_core
fi
if (( run_device == 1 )); then
	rustup run "$toolchain" cargo build --locked --release --target aarch64-apple-ios -p tessera_ios_core
fi

if command -v xcodegen >/dev/null 2>&1; then
	xcodegen generate --spec "$repo/ios/TesseraIOS/project.yml" --project "$repo/ios/TesseraIOS"
fi

if (( run_sim == 1 )); then
	destination="${TESSERA_IOS_DESTINATION:-platform=iOS Simulator,name=iPhone 18 Pro}"
	xcodebuild \
		-project "$repo/ios/TesseraIOS/TesseraIOS.xcodeproj" \
		-scheme TesseraIOS \
		-configuration Debug \
		-sdk iphonesimulator \
		-destination "$destination" \
		-derivedDataPath "$derived_data" \
		TESSERA_IOS_SIM_LIB_DIR="$sim_lib_dir" \
		CODE_SIGNING_ALLOWED=NO \
		test
fi

if (( run_device == 1 )); then
	xcodebuild \
		-project "$repo/ios/TesseraIOS/TesseraIOS.xcodeproj" \
		-scheme TesseraIOS \
		-configuration Debug \
		-sdk iphoneos \
		-destination "generic/platform=iOS" \
		-derivedDataPath "$derived_data" \
		TESSERA_IOS_DEVICE_LIB_DIR="$device_lib_dir" \
		CODE_SIGNING_ALLOWED=NO \
		build
fi
