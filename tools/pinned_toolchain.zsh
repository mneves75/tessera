# Sourced by init.sh and build.sh after they set `repo`: the toolchain rust-toolchain.toml pins,
# with its own rustc, cargo-clippy and rustfmt first on PATH and in RUSTC. `rustup run` starts the
# pinned cargo but leaves PATH as it is (rustup 1.29), so that cargo ran Homebrew's rustc 1.100
# for every crate. Returns 1 when the pinned toolchain is not installed.
toolchain="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$repo/rust-toolchain.toml")"
# `|| …` keeps a caller's `set -e` from exiting on a failed lookup before the hint below prints.
pinned_rustc="$(rustup which --toolchain "$toolchain" rustc 2>/dev/null)" || pinned_rustc=""
if [[ -z "$pinned_rustc" || "$("$pinned_rustc" --version 2>/dev/null)" != "rustc $toolchain "* ]]; then
	print -u2 "tessera: Rust $toolchain is not installed; run: rustup toolchain install $toolchain"
	return 1
fi
path=("${pinned_rustc:h}" $path)
export RUSTC="$pinned_rustc"
