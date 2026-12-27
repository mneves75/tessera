//! The user's `shortcuts.xml` (docs/spec/02-formats/shortcuts.md): read at launch through the
//! settings door, seeded with Notepad++'s shipped file when missing (SHORT-LOC-1), written back by
//! the Shortcut Mapper, Save Current Recorded Macro and the Run dialog's Save (SHORT-WRITE-1), and
//! trusted by its HMAC in `config.xml` before a saved macro or Run command runs (SHORT-TRUST-1,
//! ADR 0019). Run › Validate shortcuts.xml is [`validate`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::FutureExt as _;
use futures::future::Shared;
use gpui::{
    App, AsyncApp, BorrowAppContext as _, Context, Global, PromptLevel, Task, TaskExt as _, Window,
};
use npp_core::formats::shortcuts::{self as format, SHIPPED_FILE, Shortcuts, ShortcutsFile};
use safe_save::settings::Root;
use workspace::{MultiWorkspace, OpenOptions, OpenVisible, Workspace};

use crate::keymap::UserShortcuts;
use crate::preferences::Preferences;
use crate::themes::{Notices, Themes};

/// The file's name in the settings folder (`SHORTCUTSXML_FILENAME`, `Parameters.cpp:1678-1679`).
pub const SHORTCUTS: &str = "shortcuts.xml";

/// `config.xml`'s field for the HMAC (`Parameters.cpp:6937-6944`, 8189-8196).
const HMAC_ENTRY: &str = "shortcutsXmlHMAC";

/// Whether Tessera may replace the file: false while the file on disk is one it could not read,
/// until Validate reads it (SHORT-PARSE-1: a broken hand edit is never overwritten).
struct Door {
    writable: bool,
}

impl Global for Door {}

/// The HMAC key, once read from the Keychain or made this session (ADR 0019).
struct TrustKey(Vec<u8>);

impl Global for TrustKey {}

type KeyResult = Result<Vec<u8>, Arc<anyhow::Error>>;

/// The key's first read while it runs. All who ask meanwhile share it: two reads that both find
/// no key would each store a new one, and the last stored need not be the one that signed.
#[derive(Default)]
struct KeyRead(Option<Shared<Task<KeyResult>>>);

impl Global for KeyRead {}

/// A signing, which ends with why the file is not signed, in words for the user.
type SigningTask = Shared<Task<Result<(), String>>>;

/// Tessera's last write or validation, while its HMAC is being stored; a trust check waits for it,
/// so a macro saved a moment ago is not reported as edited by hand. `turn` counts the signings.
#[derive(Default)]
struct Signing {
    turn: usize,
    task: Option<SigningTask>,
}

impl Global for Signing {}

/// Reads `shortcuts.xml` from the settings folder the themes opened (`Parameters.cpp:1676-1720`).
pub fn init(cx: &mut App) {
    let (file, writable) = cx.update_global::<Themes, _>(|themes, _| match &themes.root {
        Some(root) => load(root, &mut themes.notices),
        None => (None, false),
    });
    if let Some(file) = file {
        cx.set_global(UserShortcuts(file));
    }
    cx.set_global(Door { writable });
}

/// The file, seeded with `SHORTCUT_XML_CONTENT` when there is none (SHORT-LOC-1), and whether it
/// may be written. One the door refuses or that does not parse gives Notepad++'s defaults and a
/// notice, and is kept.
fn load(root: &Root, notices: &mut Notices) -> (Option<ShortcutsFile>, bool) {
    let rel = Path::new(SHORTCUTS);
    let mut bytes = root.read(rel, format::MAX_BYTES + 1);
    if matches!(&bytes, Err(error) if error.is_not_found()) {
        if let Err(error) = root.seed_private(rel, SHIPPED_FILE.as_bytes()) {
            notices.refused(&error);
            return (None, false);
        }
        bytes = root.read(rel, format::MAX_BYTES + 1);
    }
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => {
            notices.refused(&error);
            return (None, false);
        }
    };
    match ShortcutsFile::parse(&bytes) {
        Ok(file) => (Some(file), true),
        Err(error) => {
            notices.push(format!(
                "“{}” could not be read ({error}); Notepad++'s default shortcuts are used, and the file is kept until Run › Validate shortcuts.xml reads it.",
                root.path().join(rel).display()
            ));
            (None, false)
        }
    }
}

/// The file's path, for messages and for opening it.
fn path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Themes>()
        .map(|themes| themes.folder.join(SHORTCUTS))
}

/// The model as read, or Notepad++'s defaults (no macro, no Run command) when there is none.
pub fn shortcuts(cx: &App) -> Shortcuts {
    cx.try_global::<UserShortcuts>()
        .map(|user| user.0.shortcuts.clone())
        .unwrap_or_default()
}

/// Rebinds the keys and rebuilds the menus from the model (`Accelerator::updateShortcuts`).
fn reload(cx: &mut App) {
    crate::keymap::load(cx);
    crate::menus::refresh(cx);
}

/// Writes `edit` to `shortcuts.xml` once the file Tessera read is trusted, then runs `then`.
/// A Tessera write signs the file, so a file another program changed is refused with
/// Notepad++'s warning and stays unsigned: only Validate, the user's review, signs content
/// Tessera did not write itself (SHORT-TRUST-1). A write or a signing that fails is reported.
pub(crate) fn change(
    edit: impl FnOnce(&mut Shortcuts) + 'static,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let trust = check(cx);
    cx.spawn_in(window, async move |workspace, cx| {
        let trust = trust.await;
        workspace.update_in(cx, |workspace, window, cx| {
            if trust != Trust::Trusted {
                warn(trust, workspace, window, cx);
                return;
            }
            match write(cx, edit) {
                Ok(signing) => {
                    then(workspace, window, cx);
                    if let Some(signing) = signing {
                        report_unsigned(signing, window, cx).detach_and_log_err(cx);
                    }
                }
                Err(error) => {
                    let answer = window.prompt(PromptLevel::Warning, &error, None, &["OK"], cx);
                    cx.background_executor().spawn(answer).detach();
                }
            }
        })
    })
    .detach_and_log_err(cx);
}

/// Changes the model with `edit` and writes the file when it differs from what was read
/// (SHORT-WRITE-1), then rebinds the keys, rebuilds the menus and stores the new HMAC. The error
/// names why nothing was written. Only [`change`] calls it, after the trust check.
fn write(cx: &mut App, edit: impl FnOnce(&mut Shortcuts)) -> Result<Option<SigningTask>, String> {
    let path = path(cx).unwrap_or_else(|| PathBuf::from(SHORTCUTS));
    if !cx.try_global::<Door>().is_some_and(|door| door.writable) {
        return Err(format!(
            "“{}” could not be read when Tessera started, so it is not replaced. Fix it, then choose Run › Validate shortcuts.xml.",
            path.display()
        ));
    }
    // Never over, or signing, bytes Tessera did not just read and check (final review 8).
    if !unchanged_on_disk(cx) {
        return Err(format!(
            "“{}” was changed outside Tessera, so it is not replaced. Review it, then choose Run › Validate shortcuts.xml.",
            path.display()
        ));
    }
    let Some(user) = cx.try_global::<UserShortcuts>() else {
        return Err(format!("“{}” is not open.", path.display()));
    };
    let mut file = user.0.clone();
    edit(&mut file.shortcuts);
    let bytes = match file.changed_bytes() {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(error) => return Err(format!("“{}” was not written: {error}.", path.display())),
    };
    let Some(root) = cx.try_global::<Themes>().and_then(|t| t.root.as_ref()) else {
        return Err(format!("“{}” has no settings folder.", path.display()));
    };
    root.write_private(Path::new(SHORTCUTS), &bytes)
        .map_err(|error| error.to_string())?;
    // What was written reads back (`ShortcutsFile::written`); it is now the file as read.
    let written = ShortcutsFile::parse(&bytes).map_err(|error| error.to_string())?;
    cx.set_global(UserShortcuts(written));
    reload(cx);
    Ok(Some(sign(bytes, cx)))
}

/// Whether the file on disk still holds the bytes Tessera parsed: read again now, through the
/// settings door. A file missing or unreadable is changed.
fn unchanged_on_disk(cx: &App) -> bool {
    let Some(user) = cx.try_global::<UserShortcuts>() else {
        return false;
    };
    let Some(root) = cx.try_global::<Themes>().and_then(|t| t.root.as_ref()) else {
        return false;
    };
    root.read(Path::new(SHORTCUTS), format::MAX_BYTES + 1)
        .is_ok_and(|bytes| bytes == user.0.bytes())
}

/// Stores the HMAC of `bytes` in `config.xml`, as Notepad++ does after its own write
/// (`Parameters.cpp:5092-5103`) and on Validate (`NppCommands.cpp:2958-2971`).
fn sign(bytes: Vec<u8>, cx: &mut App) -> SigningTask {
    let key = key(cx);
    let turn = cx.default_global::<Signing>().turn + 1;
    let task = cx
        .spawn(async move |cx| {
            let key = key.await;
            cx.update(|cx| {
                // A later write or validation signs the bytes that replaced these.
                if cx.global::<Signing>().turn != turn {
                    return Ok(());
                }
                let signed = store_hmac(key, &bytes, cx);
                // The shipped file runs without a signature ([`trusted_now`]).
                if bytes == SHIPPED_FILE.as_bytes() {
                    return Ok(());
                }
                signed
            })
        })
        .shared();
    cx.set_global(Signing {
        turn,
        task: Some(task.clone()),
    });
    task
}

/// Puts the HMAC of `bytes` under `key` in `config.xml`, or says why it is not there.
fn store_hmac(key: anyhow::Result<Vec<u8>>, bytes: &[u8], cx: &mut App) -> Result<(), String> {
    let key = key.map_err(|error| {
        log::error!("shortcuts.xml: the key could not be read: {error:#}");
        format!(
            "The Keychain did not give Tessera the key that signs shortcuts.xml ({error:#}). Macros and Run commands may not run until the file is signed. Allow the access, then choose Run › Validate shortcuts.xml."
        )
    })?;
    let stored = cx.has_global::<Preferences>() && {
        cx.global_mut::<Preferences>().record(
            HMAC_ENTRY,
            Some("value"),
            &format::hmac(&key, bytes),
        );
        crate::preferences::try_save(cx)
    };
    let action = if stored { c"sign" } else { c"sign-memory-only" };
    crate::plugins::audit::record_shortcut_trust(action, bytes.len());
    if stored {
        Ok(())
    } else {
        Err("The signature of shortcuts.xml could not be written to config.xml. If it still cannot be when Tessera quits, macros and Run commands may be blocked after the next start until you choose Run › Validate shortcuts.xml.".to_string())
    }
}

/// Waits for the signing and says why the file is not signed, in this window or, once it has
/// closed, in another editor window. Success is silent, as Notepad++'s.
fn report_unsigned(
    signing: SigningTask,
    window: &mut Window,
    cx: &mut App,
) -> crate::commands::Done {
    let own = window.window_handle();
    cx.spawn(async move |cx| {
        let Err(why) = signing.await else {
            return Ok(());
        };
        cx.update(|cx| {
            let editors = cx.windows().into_iter();
            let editors = editors.filter(|window| window.downcast::<MultiWorkspace>().is_some());
            for handle in std::iter::once(own).chain(editors) {
                let title = "“shortcuts.xml” could not be signed";
                let answer = handle.update(cx, |_, window, cx| {
                    window.prompt(PromptLevel::Warning, title, Some(&why), &["OK"], cx)
                });
                if let Ok(answer) = answer {
                    cx.background_executor().spawn(answer).detach();
                    break;
                }
            }
        });
        Ok(())
    })
}

/// The Keychain item's name: Tessera's, and its settings folder's, so two folders have two keys.
fn credential_url(cx: &App) -> String {
    let folder = cx
        .try_global::<Themes>()
        .map(|themes| themes.folder.display().to_string())
        .unwrap_or_default();
    format!("tessera-shortcuts-key:{folder}")
}

/// 32 bytes from the system's secure generator.
fn new_key() -> Vec<u8> {
    let mut key = vec![0u8; 32];
    // SAFETY: `key` is a live, writable buffer of exactly `key.len()` bytes for the whole call;
    // `arc4random_buf` writes only within it and cannot fail.
    unsafe { libc::arc4random_buf(key.as_mut_ptr().cast(), key.len()) };
    key
}

/// The HMAC key: cached, else the Keychain item, else a new one stored there (ADR 0019). Only a
/// saved macro, a Run command, a write or Validate asks, never the launch. An unreadable Keychain
/// is an error, which the trust check counts as untrusted.
fn key(cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
    if let Some(key) = cx.try_global::<TrustKey>() {
        #[cfg(test)]
        if let Some(gate) = cx.try_global::<KeyGate>() {
            let (gate, key) = (gate.0.clone(), key.0.clone());
            return cx.spawn(async move |_| {
                gate.await.ok();
                Ok(key)
            });
        }
        return Task::ready(Ok(key.0.clone()));
    }
    let read = cx.default_global::<KeyRead>().0.clone();
    let read = read.unwrap_or_else(|| {
        let read = read_key(cx).shared();
        cx.set_global(KeyRead(Some(read.clone())));
        read
    });
    cx.spawn(async move |_| read.await.map_err(|error| anyhow::anyhow!("{error:#}")))
}

/// The Keychain item, else a new one stored there. A failed read is not kept: the next asks again.
fn read_key(cx: &App) -> Task<KeyResult> {
    let url = credential_url(cx);
    let read = cx.read_credentials(&url);
    cx.spawn(async move |cx| {
        let key = async {
            match read.await? {
                Some((_, key)) if key.len() == 32 => Ok(key),
                _ => {
                    let key = new_key();
                    cx.update(|cx| cx.write_credentials(&url, SHORTCUTS, &key))
                        .await?;
                    Ok(key)
                }
            }
        }
        .await;
        cx.update(|cx| {
            cx.set_global(KeyRead(None));
            if let Ok(key) = &key {
                cx.set_global(TrustKey(key.clone()));
            }
        });
        key.map_err(Arc::new)
    })
}

/// Sets the key, for tests: the test platform's Keychain stores nothing.
#[cfg(test)]
pub(crate) fn set_key(key: &[u8], cx: &mut App) {
    cx.set_global(TrustKey(key.to_vec()));
}

/// Tests: the Keychain refuses the key, as when the user denies its prompt.
#[cfg(test)]
pub(crate) fn refuse_key(cx: &mut App) {
    let refused = Task::ready(Err(Arc::new(anyhow::anyhow!("access refused"))));
    cx.set_global(KeyRead(Some(refused.shared())));
}

/// Tests: the key is handed out only once `gate` resolves, as a Keychain read would be.
#[cfg(test)]
struct KeyGate(Shared<futures::channel::oneshot::Receiver<()>>);

#[cfg(test)]
impl Global for KeyGate {}

#[cfg(test)]
pub(crate) fn gate_key(gate: futures::channel::oneshot::Receiver<()>, cx: &mut App) {
    cx.set_global(KeyGate(gate.shared()));
}

/// What the trust check found (`NppCommands.cpp:4330-4375`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    /// `config.xml` holds no HMAC.
    Missing,
    /// The HMAC is not the file's: edited outside Tessera, imported, or the key is gone.
    Tampered,
}

/// The trust check's waits, none of which decides anything: a signing in progress, then the
/// key when the file Tessera parsed needs one (the Keychain; not for the shipped file, nor when
/// `config.xml` holds no HMAC). [`trusted_now`] decides afterwards, from the file read then.
async fn prepare(cx: &AsyncApp) -> Option<anyhow::Result<Vec<u8>>> {
    let pending = cx.update(|cx| cx.try_global::<Signing>().and_then(|s| s.task.clone()));
    if let Some(pending) = pending {
        pending.await.ok(); // reported where the signing began
    }
    let needs_key = cx.update(|cx| {
        cx.try_global::<UserShortcuts>()
            .is_some_and(|user| user.0.bytes() != SHIPPED_FILE.as_bytes())
            && !stored_hmac(cx).is_empty()
    });
    if needs_key {
        Some(cx.update(key).await)
    } else {
        None
    }
}

/// `config.xml`'s HMAC of `shortcuts.xml`, empty when there is none.
fn stored_hmac(cx: &App) -> String {
    cx.try_global::<Preferences>()
        .and_then(|p| p.config.value(HMAC_ENTRY, Some("value")))
        .unwrap_or_default()
        .to_string()
}

/// The trust check's decision, with no await in it, so the caller acts in the same update: reads
/// `shortcuts.xml` once, through the settings door, and trusts those bytes when they are the ones
/// Tessera parsed (`Tampered` otherwise: changed outside Tessera since it was read, final
/// review 8) and their HMAC is `config.xml`'s under `key`. The shipped file is trusted without
/// one: it is Tessera's own constant, written on first run, where Notepad++ stores its HMAC at
/// that write (`Parameters.cpp:1689-1699`) and Tessera does not ask the Keychain at launch. The
/// model returned is parsed from those same bytes, never taken from the cache (final review 2).
/// Without a file there is no saved macro or command: Notepad++'s defaults.
fn trusted_now(key: Option<&anyhow::Result<Vec<u8>>>, cx: &App) -> Result<Shortcuts, Trust> {
    let Some(user) = cx.try_global::<UserShortcuts>() else {
        return Ok(Shortcuts::default());
    };
    let Some(root) = cx.try_global::<Themes>().and_then(|t| t.root.as_ref()) else {
        return Err(Trust::Tampered);
    };
    let Ok(bytes) = root.read(Path::new(SHORTCUTS), format::MAX_BYTES + 1) else {
        return Err(Trust::Tampered);
    };
    if bytes != user.0.bytes() {
        return Err(Trust::Tampered);
    }
    let parsed = || {
        ShortcutsFile::parse(&bytes)
            .map(|file| file.shortcuts)
            .map_err(|_| Trust::Tampered)
    };
    if bytes == SHIPPED_FILE.as_bytes() {
        return parsed();
    }
    let stored = stored_hmac(cx);
    if stored.is_empty() {
        return Err(Trust::Missing);
    }
    use subtle::ConstantTimeEq as _;
    match key {
        Some(Ok(key))
            if bool::from(
                format::hmac(key, &bytes)
                    .as_bytes()
                    .ct_eq(stored.as_bytes()),
            ) =>
        {
            parsed()
        }
        _ => Err(Trust::Tampered),
    }
}

/// Whether `shortcuts.xml` is trusted now (`NppCommands.cpp:4330-4375`): [`prepare`], then
/// [`trusted_now`].
pub fn check(cx: &App) -> Task<Trust> {
    cx.spawn(async move |cx| {
        let key = prepare(cx).await;
        cx.update(|cx| match trusted_now(key.as_ref(), cx) {
            Ok(_) => Trust::Trusted,
            Err(refused) => refused,
        })
    })
}

/// Runs `run` once the file is trusted, with the model parsed from the bytes the check read in
/// that same update, right before `run`, after every await (final review 2). Otherwise, as
/// Notepad++ does, opens `shortcuts.xml` read-only for review and says why nothing ran
/// (`NppCommands.cpp:4330-4375`, `NppBigSwitch.cpp:1683-1730`).
pub(crate) fn guarded(
    window: &mut Window,
    cx: &mut Context<Workspace>,
    run: impl FnOnce(
        Shortcuts,
        &mut Workspace,
        &mut Window,
        &mut Context<Workspace>,
    ) -> crate::commands::Done
    + 'static,
) -> crate::commands::Done {
    cx.spawn_in(window, async move |workspace, cx| {
        let key = prepare(cx).await;
        let done = workspace.update_in(cx, |workspace, window, cx| {
            match trusted_now(key.as_ref(), cx) {
                Ok(shortcuts) => Some(run(shortcuts, workspace, window, cx)),
                Err(refused) => {
                    warn(refused, workspace, window, cx);
                    None
                }
            }
        })?;
        match done {
            Some(done) => done.await,
            None => Ok(()),
        }
    })
}

fn warn(trust: Trust, workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    // `ShortcutsXmlHMACMissing` and `ShortcutsXmlTampered` (`NppCommands.cpp:4346-4375`).
    let (key, detail) = match trust {
        Trust::Missing => (
            "ShortcutsXmlHMACMissing",
            "The security information for shortcuts.xml is missing in config.xml.\n\nFor security reasons, the integrity of shortcuts.xml will be checked. To run your customized command, please review the opened shortcuts.xml. If the file content is OK, use \"Validate shortcuts.xml\" from the \"Run\" menu to confirm it.",
        ),
        _ => (
            "ShortcutsXmlTampered",
            "The shortcuts.xml file appears to have been modified manually.\n\nFor security reasons, please review the opened shortcuts.xml. If the file content is OK, use \"Validate shortcuts.xml\" from the \"Run\" menu to confirm it.",
        ),
    };
    let (title, detail) =
        crate::localization::message(cx, key, "Security Warning", detail, 0, None);
    if let Some(path) = path(cx) {
        let opened = workspace.open_abs_path(
            path,
            OpenOptions {
                visible: Some(OpenVisible::None),
                ..Default::default()
            },
            window,
            cx,
        );
        cx.spawn(async move |_, cx| {
            let item = opened.await?;
            cx.update(|cx| {
                if let Some(editor) = item.downcast::<editor::Editor>() {
                    editor.update(cx, |editor, _| editor.set_read_only(true));
                }
            });
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &["OK"], cx);
    cx.background_executor().spawn(answer).detach();
}

/// Run › Validate shortcuts.xml (`NppCommands.cpp:2958-2971`): the file's HMAC goes to
/// `config.xml`, so its macros and Run commands may run. Nothing in it runs here. Tessera reads
/// the file again and validates the bytes it parses, which become the model, so what is trusted
/// is what runs; a file it cannot read is reported and not validated (deviation: Notepad++
/// stores the HMAC of any bytes).
pub(crate) fn validate(window: &mut Window, cx: &mut Context<Workspace>) -> crate::commands::Done {
    let path = path(cx).unwrap_or_else(|| PathBuf::from(SHORTCUTS));
    let read = match cx.try_global::<Themes>().and_then(|t| t.root.as_ref()) {
        None => Err("there is no settings folder".to_string()),
        Some(root) => root
            .read(Path::new(SHORTCUTS), format::MAX_BYTES + 1)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                ShortcutsFile::parse(&bytes)
                    .map(|file| (bytes, file))
                    .map_err(|error| error.to_string())
            }),
    };
    match read {
        Err(problem) => {
            let detail = format!(
                "“{}” was not validated: {problem}. Its macros and Run commands stay blocked until it can be read and is validated.",
                path.display()
            );
            let answer = window.prompt(
                PromptLevel::Warning,
                "Validate shortcuts.xml",
                Some(&detail),
                &["OK"],
                cx,
            );
            cx.background_executor().spawn(answer).detach();
            crate::commands::done()
        }
        Ok((bytes, file)) => {
            cx.set_global(UserShortcuts(file));
            cx.set_global(Door { writable: true });
            reload(cx);
            let signing = sign(bytes, cx);
            report_unsigned(signing, window, cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// Two signings on first use get one key; the test Keychain never has one.
    #[gpui::test]
    async fn two_first_uses_share_one_key(cx: &mut gpui::TestAppContext) {
        let (first, second) = cx.update(|cx| (key(cx), key(cx)));
        let first = first.await.expect("a key");
        assert_eq!(first, second.await.expect("a key"));
        assert_eq!(first, cx.update(key).await.expect("the cached key"));
    }

    #[gpui::test]
    fn shortcuts_xml_is_seeded_and_written_private_0600(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = std::fs::canonicalize(dir.path()).expect("real");
        let root = Root::open(&real).expect("root");
        let mut notices = Notices::default();
        let (file, writable) = load(&root, &mut notices);
        assert!(writable && file.is_some());
        let mode = std::fs::metadata(real.join(SHORTCUTS))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "seeded shortcuts.xml must be 0600");

        // Now test write() preserves/enforces 0600 even if file was 0644 on disk.
        std::fs::set_permissions(real.join(SHORTCUTS), std::fs::Permissions::from_mode(0o644))
            .expect("chmod");
        cx.update(|cx| {
            crate::themes::init(&real, cx);
            cx.set_global(UserShortcuts(file.expect("file")));
            cx.set_global(Door { writable: true });
            set_key(&[7u8; 32], cx);
            write(cx, |shortcuts| {
                shortcuts
                    .user_commands
                    .push(npp_core::formats::shortcuts::UserCommand {
                        name: "Echo".to_owned(),
                        key: npp_core::shortcuts::KeyCombo {
                            ctrl: false,
                            alt: false,
                            shift: false,
                            key: 0,
                        },
                        folder: String::new(),
                        command: "echo hi".to_owned(),
                    });
            })
            .expect("write");
        });
        let mode = std::fs::metadata(real.join(SHORTCUTS))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "written shortcuts.xml must be 0600");
    }
}
