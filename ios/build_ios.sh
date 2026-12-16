#!/bin/zsh
# Builds libtessera_ios_core.a and libagentnotes_ios_core.a for iOS Simulator and/or iOS device
# targets and verifies TesseraIOS and AgentNotesIOS.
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
# Match project.yml for the C/C++ dependencies Cargo builds against the installed SDK.
export IPHONEOS_DEPLOYMENT_TARGET=26.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
sim_lib_dir="$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release"
device_lib_dir="$CARGO_TARGET_DIR/aarch64-apple-ios/release"
derived_data="$root/ios-derived"
# Each app: Xcode project name, its Rust core crate, and the build-setting prefix for its library.
apps=(TesseraIOS:tessera_ios_core:TESSERA_IOS AgentNotesIOS:agentnotes_ios_core:AGENTNOTES_IOS)
crates=(-p tessera_ios_core -p agentnotes_ios_core)

if (( run_sim == 1 )); then
	rustup run "$toolchain" cargo build --locked --release --target aarch64-apple-ios-sim $crates
fi
if (( run_device == 1 )); then
	rustup run "$toolchain" cargo build --locked --release --target aarch64-apple-ios $crates
fi

if command -v xcodegen >/dev/null 2>&1; then
	for app in $apps; do
		name="${app%%:*}"
		xcodegen generate --spec "$repo/ios/$name/project.yml" --project "$repo/ios/$name"
	done
fi

if (( run_sim == 1 )); then
	destination="${TESSERA_IOS_DESTINATION:-}"
	if [[ -z "$destination" ]]; then
		discovered_id="$(python3 -I - <<'PY'
import json, subprocess

try:
    raw = subprocess.check_output(
        ["xcrun", "simctl", "list", "devices", "available", "-j"],
        stderr=subprocess.DEVNULL,
        text=True,
    )
    devices_by_runtime = json.loads(raw).get("devices", {})
except Exception:
    devices_by_runtime = {}

candidates = []
for runtime, devices in devices_by_runtime.items():
    if ".iOS-" not in runtime:
        continue
    ver_str = runtime.rsplit(".iOS-", 1)[-1]
    ver_parts = tuple(int(p) if p.isdigit() else 0 for p in ver_str.split("-"))
    for dev in devices:
        if not dev.get("isAvailable", True):
            continue
        name = dev.get("name", "")
        udid = dev.get("udid", "")
        if "iPhone" in name and udid:
            booted = 1 if dev.get("state") == "Booted" else 0
            candidates.append((booted, ver_parts, name, udid))

if candidates:
    candidates.sort(key=lambda item: (item[0], item[1], item[2]), reverse=True)
    print(f"platform=iOS Simulator,id={candidates[0][3]}")
PY
)"
		destination="${discovered_id:-platform=iOS Simulator,name=iPhone 18 Pro}"
	fi
	for app in $apps; do
		name="${app%%:*}"
		prefix="${app##*:}"
		# Disable Clang stat cache so Xcode 27's FSEvents validation does not stall across apps sharing derived data.
		xcodebuild \
			-project "$repo/ios/$name/$name.xcodeproj" \
			-scheme "$name" \
			-configuration Debug \
			-sdk iphonesimulator \
			-destination "$destination" \
			-derivedDataPath "$derived_data" \
			"${prefix}_SIM_LIB_DIR=$sim_lib_dir" \
			SDK_STAT_CACHE_ENABLE=NO \
			CODE_SIGNING_ALLOWED=NO \
			test
	done
fi

if (( run_device == 1 )); then
	for app in $apps; do
		name="${app%%:*}"
		prefix="${app##*:}"
		xcodebuild \
			-project "$repo/ios/$name/$name.xcodeproj" \
			-scheme "$name" \
			-configuration Debug \
			-sdk iphoneos \
			-destination "generic/platform=iOS" \
			-derivedDataPath "$derived_data" \
			"${prefix}_DEVICE_LIB_DIR=$device_lib_dir" \
			SDK_STAT_CACHE_ENABLE=NO \
			CODE_SIGNING_ALLOWED=NO \
			build
	done
fi
