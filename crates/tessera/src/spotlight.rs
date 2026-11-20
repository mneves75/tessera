//! MAC-SPOT-1 (ADR 0021): "Index recent files in Spotlight", a Tessera-only setting (MAC-PREF-1,
//! `UserDefaults` key [`KEY`]), off by default. While it is on, a file the user opens is indexed
//! by its path and name only, never its contents. While it is off, nothing reaches Spotlight;
//! turning it off removes what Tessera indexed.

use std::path::Path;

use gpui::{App, Global};
use workspace::Workspace;

/// The `UserDefaults` key of the setting (MAC-PREF-1).
pub const KEY: &str = "TesseraIndexRecentFilesInSpotlight";

/// The setting's label in Preferences (ADR 0021).
pub const LABEL: &str = "Index recent files in Spotlight";

struct Spotlight {
    backend: Backend,
}

impl Global for Spotlight {}

/// Tests read and write the setting in memory and record what would reach Spotlight, so no test
/// writes the user's defaults or the system index.
#[cfg(test)]
type Backend = tests::Recorder;
#[cfg(not(test))]
type Backend = system::System;

pub fn init(cx: &mut App) {
    cx.set_global(Spotlight {
        backend: Backend::default(),
    });
    cx.observe_new(|_: &mut Workspace, window, cx| {
        if window.is_none() {
            return;
        }
        cx.subscribe(&cx.entity(), |workspace, _, event, cx| {
            if let workspace::Event::ItemAdded { item } = event {
                let project = workspace.project().read(cx);
                let path = item
                    .project_path(cx)
                    .and_then(|path| project.absolute_path(&path, cx));
                if let Some(path) = path {
                    opened(&path, cx);
                }
            }
        })
        .detach();
    })
    .detach();
}

/// Whether the setting is on; off when unset.
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<Spotlight>()
        .is_some_and(|spotlight| spotlight.backend.read())
}

/// Turns the setting on or off; off removes every item Tessera indexed.
pub fn set_enabled(on: bool, cx: &mut App) {
    let Some(spotlight) = cx.try_global::<Spotlight>() else {
        return;
    };
    spotlight.backend.write(on);
    if !on {
        spotlight.backend.forget_all();
    }
}

/// A file the user opened: indexed by path and name while the setting is on, else nothing.
fn opened(path: &Path, cx: &App) {
    let Some(spotlight) = cx.try_global::<Spotlight>() else {
        return;
    };
    if !spotlight.backend.read() {
        return;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    spotlight.backend.index(path, &name);
}

#[cfg(not(test))]
mod system {
    use std::ffi::{CString, c_void};
    use std::path::Path;

    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject};

    #[link(name = "CoreSpotlight", kind = "framework")]
    unsafe extern "C" {}

    /// A nil completion handler, encoded as the block Core Spotlight's methods declare.
    #[repr(transparent)]
    struct NoBlock(*const c_void);

    // SAFETY: a pointer-sized value passed where the method takes a block pointer.
    unsafe impl Encode for NoBlock {
        const ENCODING: Encoding = Encoding::Block;
    }

    // SAFETY: as above, a pointer to it is a pointer to a block pointer.
    unsafe impl RefEncode for NoBlock {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Block);
    }

    /// The domain Tessera's items are indexed under.
    const DOMAIN: &str = "recent";

    #[derive(Default)]
    pub(super) struct System;

    fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
        let text = CString::new(text).ok()?;
        // SAFETY: a NUL-terminated UTF-8 string, copied by NSString.
        unsafe { msg_send![objc2::class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    fn defaults() -> Retained<AnyObject> {
        // SAFETY: `+[NSUserDefaults standardUserDefaults]` takes no argument and returns a
        // non-nil object, retained here.
        unsafe { msg_send![objc2::class!(NSUserDefaults), standardUserDefaults] }
    }

    fn index() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"CSSearchableIndex")?;
        // SAFETY: `class` is `CSSearchableIndex`, looked up above; `defaultSearchableIndex`
        // takes no argument and its result, nil or not, is retained here.
        unsafe { msg_send![class, defaultSearchableIndex] }
    }

    impl System {
        pub(super) fn read(&self) -> bool {
            autoreleasepool(|_| {
                let Some(key) = ns_string(super::KEY) else {
                    return false;
                };
                // SAFETY: `boolForKey:` takes an NSString and returns NO when the key is unset.
                unsafe { msg_send![&*defaults(), boolForKey: &*key] }
            })
        }

        pub(super) fn write(&self, on: bool) {
            autoreleasepool(|_| {
                if let Some(key) = ns_string(super::KEY) {
                    // SAFETY: `setBool:forKey:` takes a BOOL and an NSString.
                    unsafe { msg_send![&*defaults(), setBool: on, forKey: &*key] }
                }
            });
        }

        /// One item: its identifier and URL are the path, its title the name; no text of the
        /// file is read or given.
        pub(super) fn index(&self, path: &Path, name: &str) {
            autoreleasepool(|_| {
                let (Some(index), Some(set_class), Some(item_class)) = (
                    index(),
                    AnyClass::get(c"CSSearchableItemAttributeSet"),
                    AnyClass::get(c"CSSearchableItem"),
                ) else {
                    return;
                };
                let path_text = path.to_string_lossy();
                let (Some(id), Some(title), Some(kind), Some(domain)) = (
                    ns_string(&path_text),
                    ns_string(name),
                    ns_string("public.item"),
                    ns_string(DOMAIN),
                ) else {
                    return;
                };
                // SAFETY: Foundation and Core Spotlight calls with the argument types their
                // selectors declare; every object is retained while it is used.
                unsafe {
                    let url: Retained<AnyObject> =
                        msg_send![objc2::class!(NSURL), fileURLWithPath: &*id];
                    let set: Allocated<AnyObject> = msg_send![set_class, alloc];
                    let set: Retained<AnyObject> = msg_send![set, initWithItemContentType: &*kind];
                    let _: () = msg_send![&*set, setTitle: &*title];
                    let _: () = msg_send![&*set, setDisplayName: &*title];
                    let _: () = msg_send![&*set, setContentURL: &*url];
                    let item: Allocated<AnyObject> = msg_send![item_class, alloc];
                    let item: Retained<AnyObject> = msg_send![
                        item,
                        initWithUniqueIdentifier: &*id,
                        domainIdentifier: &*domain,
                        attributeSet: &*set
                    ];
                    let items: Retained<AnyObject> =
                        msg_send![objc2::class!(NSArray), arrayWithObject: &*item];
                    let _: () = msg_send![
                        &*index,
                        indexSearchableItems: &*items,
                        completionHandler: NoBlock(std::ptr::null())
                    ];
                }
            });
        }

        pub(super) fn forget_all(&self) {
            autoreleasepool(|_| {
                let Some(index) = index() else {
                    return;
                };
                // SAFETY: Core Spotlight's call with a nil completion handler.
                unsafe {
                    let _: () = msg_send![
                        &*index,
                        deleteAllSearchableItemsWithCompletionHandler: NoBlock(std::ptr::null())
                    ];
                }
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};

    use gpui::TestAppContext;

    /// What would have reached Spotlight.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Call {
        Index { path: PathBuf, name: String },
        ForgetAll,
    }

    #[derive(Default)]
    pub(crate) struct Recorder {
        on: Cell<bool>,
        calls: RefCell<Vec<Call>>,
    }

    impl Recorder {
        pub(super) fn read(&self) -> bool {
            self.on.get()
        }

        pub(super) fn write(&self, on: bool) {
            self.on.set(on);
        }

        pub(super) fn index(&self, path: &Path, name: &str) {
            self.calls.borrow_mut().push(Call::Index {
                path: path.to_path_buf(),
                name: name.to_owned(),
            });
        }

        pub(super) fn forget_all(&self) {
            self.calls.borrow_mut().push(Call::ForgetAll);
        }
    }

    fn calls(cx: &mut TestAppContext) -> Vec<Call> {
        cx.update(|cx| {
            cx.global::<super::Spotlight>()
                .backend
                .calls
                .borrow()
                .clone()
        })
    }

    async fn open(
        path: &Path,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
        cx: &mut TestAppContext,
    ) {
        let open = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(
                        path.to_path_buf(),
                        workspace::OpenOptions::default(),
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        open.await.expect("opened");
        cx.run_until_parked();
    }

    /// MAC-SPOT-1, MAC-PREF-1: off by default, opening files sends Spotlight nothing; the
    /// Preferences dialog's Tessera page turns it on, and a file opened then is indexed by its
    /// path and name only; turning it off removes Tessera's items and indexes nothing more.
    #[gpui::test]
    async fn spotlight_gets_nothing_while_the_setting_is_off(cx: &mut TestAppContext) {
        use crate::highlight::tests::{command, file, menu, window_with};
        use crate::preferences_dialog::{PreferencesDialog, TESSERA_PAGE};
        assert_eq!(super::KEY, "TesseraIndexRecentFilesInSpotlight");
        let (folder, a) = file("a.txt", "secret text\n");
        let (window, workspace, _editor) = window_with(a, cx).await;
        let b = folder.path().canonicalize().expect("real").join("b.txt");
        std::fs::write(&b, "more secret text\n").expect("write");
        open(&b, window, &workspace, cx).await;
        assert!(!cx.update(|cx| super::enabled(cx)), "off by default");
        assert_eq!(calls(cx), [], "nothing reaches Spotlight while off");

        menu(command("IDM_SETTING_PREFERENCE"), window, &workspace, cx);
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<PreferencesDialog>(cx)
            })
            .expect("the dialog opens");
        dialog.update(cx, |dialog, cx| {
            dialog.select_page(TESSERA_PAGE, cx);
            dialog.toggle_spotlight(cx);
        });
        assert!(cx.update(|cx| super::enabled(cx)));
        let c = folder.path().canonicalize().expect("real").join("c.txt");
        std::fs::write(&c, "still secret\n").expect("write");
        open(&c, window, &workspace, cx).await;
        assert_eq!(
            calls(cx),
            [Call::Index {
                path: c.clone(),
                name: "c.txt".to_owned()
            }]
        );

        dialog.update(cx, |dialog, cx| dialog.toggle_spotlight(cx));
        let d = folder.path().canonicalize().expect("real").join("d.txt");
        std::fs::write(&d, "d\n").expect("write");
        open(&d, window, &workspace, cx).await;
        let all = calls(cx);
        assert_eq!(all.last(), Some(&Call::ForgetAll));
        assert_eq!(all.len(), 2, "nothing indexed after it is off: {all:?}");
    }
}
