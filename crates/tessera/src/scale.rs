//! Ticket 10 of docs/specs/m1-encodings/plan.md: a 200 MB document opened and saved through
//! Tessera's real path (Zed's buffer over `TesseraFs`, the read door, `safe_save`), byte-exact.
//! The fixture is generated in a temporary folder and deleted with it; nothing large is tracked.
//!
//! Ignored by default (minutes in a debug build). Run it, with peak memory, by:
//! `/usr/bin/time -l <target>/debug/deps/tessera-<hash> --ignored --exact scale::two_hundred_megabytes_save_byte_exact`
//! (`maximum resident set size` is the peak), or through cargo:
//! `rustup run 1.98.1 cargo test -p tessera -- --ignored two_hundred_megabytes`.

use std::time::{Duration, Instant};

use editor::Editor;
use gpui::TestAppContext;
use workspace::MultiWorkspace;

const SIZE: usize = 200 * 1024 * 1024;

/// Lines of ASCII with a multi-byte UTF-8 character every few lines, LF endings, no BOM: a file
/// Tessera loads losslessly as UTF-8 and must write back unchanged.
fn fixture() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SIZE + 128);
    let mut line = 0u64;
    while bytes.len() < SIZE {
        line += 1;
        let text = if line.is_multiple_of(7) {
            format!(
                "{line:>10} déjà vu — ü ∑ 日本 {}\n",
                "x".repeat((line % 50) as usize)
            )
        } else {
            format!(
                "{line:>10} the quick brown fox jumps over the lazy dog {}\n",
                line % 997
            )
        };
        bytes.extend_from_slice(text.as_bytes());
    }
    bytes
}

#[gpui::test]
#[ignore = "200 MB; minutes in a debug build. See the module comment."]
async fn two_hundred_megabytes_save_byte_exact(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("large.txt");
    let original = fixture();
    std::fs::write(&path, &original).expect("write the fixture");

    let started = Instant::now();
    let app_state = crate::tests::real_app_state(cx);
    cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
        .await
        .expect("window");
    let window = cx
        .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
        .expect("a workspace window");
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let mut buffer = None;
    let deadline = Instant::now() + Duration::from_secs(600);
    while buffer.is_none() {
        assert!(Instant::now() < deadline, "the document never opened");
        cx.run_until_parked();
        buffer = workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_item_as::<Editor>(cx)?;
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            (!buffer.read(cx).is_empty()).then_some(buffer)
        });
        if buffer.is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let buffer = buffer.expect("a buffer");
    let opened = started.elapsed();
    assert_eq!(
        buffer.read_with(cx, |buffer, _| buffer.len()),
        original.len(),
        "every byte loaded as text"
    );

    // An edit, so the save is a real write, not a skipped clean save.
    buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let saving = Instant::now();
    project
        .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
        .await
        .expect("saved");
    let saved = saving.elapsed();
    let disk = std::fs::read(&path).expect("read back");
    assert_eq!(disk.len(), original.len() + 1);
    assert!(
        disk[0] == b'x' && disk[1..] == original[..],
        "written back byte-exact"
    );
    assert!(!buffer.read_with(cx, |buffer, _| buffer.is_dirty()));
    eprintln!(
        "scale: {} bytes, opened in {opened:?}, saved in {saved:?}",
        original.len()
    );
}
