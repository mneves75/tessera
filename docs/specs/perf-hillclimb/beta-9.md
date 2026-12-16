# Beta 9 bundle builds and CI

The macOS bundle script compiles App Intents with Swift and links that object
into Tessera. Cargo tracks its path and modification time. Beta 8 passed a
different temporary path on every invocation. A test at the Cargo boundary
observed different paths for identical inputs.

## Isolating the cause

Two independent compilations on Apple silicon produced objects of 173,864
bytes each. Before the change they differed at offsets 39,576 through 39,591,
the 16 bytes of `__swift_modhash` identified by `otool -l`. Running Swift
from each temporary directory with relative output and protocol paths made
the objects identical. The 8,778 bytes of extracted App Intents metadata
matched across the old and new builds.

The [publication model](../../formal/intent-object/README.md) covers the
handoff to Cargo. The compiler still runs. The script verifies the selected
object before every use, and a byte change gives it a different link path.
The bundle and signatures are still generated afresh.

## Reproduce

Use the pinned toolchain in [AGENTS.md](../../../AGENTS.md). Set
`TESSERA_BUILD_ROOT` and `CARGO_TARGET_DIR` to private directories outside
the repository. Keep the same directories and toolchain between runs.
Run the following on macOS with Xcode installed.

```sh
python3 -I tests/scripts_test.py ScriptReview.test_bundle_reuses_only_identical_intent_objects
for name in first second; do
  tools/build_front_document_intents.sh "$TESSERA_BUILD_ROOT/$name" "$TESSERA_BUILD_ROOT/$name/resources"
done
cmp "$TESSERA_BUILD_ROOT/first/TesseraFrontDocumentIntents.o" "$TESSERA_BUILD_ROOT/second/TesseraFrontDocumentIntents.o"
/usr/bin/time -p ./build.sh
shasum -a 256 "$CARGO_TARGET_DIR/release/tessera"
stat -f '%m' "$CARGO_TARGET_DIR/release/tessera"
/usr/bin/time -p ./build.sh
shasum -a 256 "$CARGO_TARGET_DIR/release/tessera"
stat -f '%m' "$CARGO_TARGET_DIR/release/tessera"
codesign --verify --deep --strict "$TESSERA_BUILD_ROOT/app/Tessera.app"
```

On Apple silicon with Xcode 27.3 the repeat build took 10.53 seconds,
including 1.45 seconds for Cargo. Cargo skipped compiling Tessera. The
executable kept the same SHA-256 and modification time even though its
inode changed. This is a warm build measurement, with no cold-build
speedup inferred. A plain cargo build in between can invalidate
that result because it omits the Swift link inputs. Run one bundle writer
per destination at a time. Each distinct input leaves one small object in
the build root's apple directory. Retire that directory with the build root
when idle. If validation fails, move the reported file aside before retrying.

## CI

[The beta 8 PR run](https://github.com/mneves75/tessera/actions/runs/49431530443)
spent 103 seconds restoring the macOS workspace cache and 123 seconds in
its post-step. Only main now publishes Rust caches. PR and tag jobs can
still restore them. A PR that changes dependencies may have to rebuild
them on each push. The macOS native job now checks the real Swift outputs
and the cache refusal cases. All existing test commands remain enabled.

These checks measure build reuse. They do not measure editor latency,
network traffic from the running apps or total suite acceleration.
