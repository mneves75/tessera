# App Intents link inputs

[The bundle script](../../../build.sh) compiles an object in a fresh directory
alongside fresh metadata. Two builds can try to publish an object at the same
SHA-256 path. A hard link creates a complete entry only if the name is free.
Each build checks the file and compares its bytes with its own freshly compiled
object before handing the path to Cargo.

The model covers one path and two builders. The initial entry can be absent,
correct or wrong. Different inputs at one key stand for a collision, so the
invariant does not require hashes to be unique. An accepted entry must keep
matching its builder until Cargo consumes it. This assumes cooperating writers,
atomic link creation and no external cache cleanup during a build. It abstracts
compiler behavior, permissions, metadata generation and signing.

Run `docs/formal/check.sh docs/formal/intent-object`. The normal model exits 0.
Replacing an entry after another builder checks it violates the invariant.
Trusting an existing entry without comparing it also fails. Both variants
exit 12. The script regression test exercises the real handoff with a stub
compiler and Cargo, including a corrupt file and a symbolic link.
