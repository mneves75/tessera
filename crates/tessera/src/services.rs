//! MAC-SVC-1: AppKit services for selected text and files. Text opens as an untitled document
//! like `tessera -`; file URLs enter the same queue as Finder's Open With requests.

use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use futures::channel::mpsc::UnboundedSender;
use gpui::App;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ClassBuilder, Sel};
use objc2::{ClassType as _, class, msg_send, sel};
use objc2_app_kit::NSPasteboard;
use objc2_foundation::{NSArray, NSURL};
use workspace::AppState;

static TEXTS: OnceLock<UnboundedSender<String>> = OnceLock::new();
static FILES: OnceLock<UnboundedSender<Vec<PathBuf>>> = OnceLock::new();

/// `NSPasteboardTypeString`.
const STRING_TYPE: &CStr = c"public.utf8-plain-text";

/// The text of `pasteboard`'s string, if it has one.
///
/// # Safety
/// `pasteboard` is an `NSPasteboard` or null.
unsafe fn pasteboard_text(pasteboard: *mut AnyObject) -> Option<String> {
    if pasteboard.is_null() {
        return None;
    }
    // SAFETY: NUL-terminated UTF-8 copied by NSString; `stringForType:` takes an NSString and
    // returns an NSString or nil; `UTF8String` is valid while the string lives, and it is
    // copied before the autoreleased string goes.
    unsafe {
        let kind: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: STRING_TYPE.as_ptr()];
        let text: *mut AnyObject = msg_send![pasteboard, stringForType: kind];
        if text.is_null() {
            return None;
        }
        let utf8: *const std::ffi::c_char = msg_send![text, UTF8String];
        (!utf8.is_null()).then(|| CStr::from_ptr(utf8).to_string_lossy().into_owned())
    }
}

/// `-newDocumentWithSelection:userData:error:`, the service's message.
extern "C-unwind" fn new_document_with_selection(
    _: &AnyObject,
    _: Sel,
    pasteboard: *mut AnyObject,
    _: *mut AnyObject,
    error: *mut *mut AnyObject,
) {
    // SAFETY: AppKit passes the service's NSPasteboard.
    let text = unsafe { pasteboard_text(pasteboard) };
    let failure = match (text, TEXTS.get()) {
        (None, _) => c"The service was given no text.",
        (Some(text), Some(texts)) => match texts.unbounded_send(text) {
            Ok(()) => return,
            Err(_) => c"Tessera is not ready for the service.",
        },
        (Some(_), None) => c"Tessera is not ready for the service.",
    };
    service_error(error, failure);
}

fn pasteboard_files(pasteboard: &NSPasteboard) -> Vec<PathBuf> {
    let classes = NSArray::from_slice(&[NSURL::class()]);
    // SAFETY: NSURL conforms to NSPasteboardReading and the optional settings are absent.
    let Some(objects) = (unsafe { pasteboard.readObjectsForClasses_options(&classes, None) })
    else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for object in objects.to_vec() {
        let Ok(url) = object.downcast::<NSURL>() else {
            continue;
        };
        if !url.isFileURL()
            || url.host().is_some_and(|host| {
                !host.is_empty() && !host.to_string().eq_ignore_ascii_case("localhost")
            })
        {
            continue;
        }
        // SAFETY: a file URL owns its NUL-terminated representation until the URL is dropped.
        let path = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) };
        let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
        if path.is_absolute() {
            paths.push(path);
        }
    }
    paths
}

extern "C-unwind" fn open_files(
    _: &AnyObject,
    _: Sel,
    pasteboard: *mut NSPasteboard,
    _: *mut AnyObject,
    error: *mut *mut AnyObject,
) {
    // SAFETY: AppKit passes an NSPasteboard retained for this method call, or nil.
    let paths = unsafe { pasteboard.as_ref() }.map_or_else(Vec::new, pasteboard_files);
    if paths.is_empty() {
        service_error(error, c"The service was given no local file URLs.");
    } else if FILES
        .get()
        .is_none_or(|files| files.unbounded_send(paths).is_err())
    {
        service_error(error, c"Tessera is not ready for the service.");
    }
}

fn service_error(error: *mut *mut AnyObject, message: &CStr) {
    if !error.is_null() {
        // SAFETY: AppKit's out-parameter receives an autoreleased NSString.
        unsafe {
            *error = msg_send![class!(NSString), stringWithUTF8String: message.as_ptr()];
        }
    }
}

/// Registers the provider once after app startup.
pub fn start(app_state: Arc<AppState>, files: UnboundedSender<Vec<PathBuf>>, cx: &mut App) {
    let (texts_tx, mut texts_rx) = futures::channel::mpsc::unbounded::<String>();
    if TEXTS.set(texts_tx).is_err() {
        return;
    }
    let _ = FILES.set(files);
    register_provider();
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        while let Some(text) = texts_rx.next().await {
            cx.update(|cx| cx.activate(true));
            if let Err(error) =
                crate::cli_server::untitled(text.into_bytes(), app_state.clone(), cx).await
            {
                log::error!("the service's text did not open: {error:#}");
            }
        }
    })
    .detach();
}

fn provider_class() -> Option<&'static objc2::runtime::AnyClass> {
    let Some(mut class) = ClassBuilder::new(c"TesseraServicesProvider", class!(NSObject)) else {
        return objc2::runtime::AnyClass::get(c"TesseraServicesProvider");
    };
    // SAFETY: the method matches `newDocumentWithSelection:userData:error:`'s Objective-C
    // signature (self, _cmd, NSPasteboard *, NSString *, NSString **) -> void.
    unsafe {
        class.add_method(
            sel!(newDocumentWithSelection:userData:error:),
            new_document_with_selection as extern "C-unwind" fn(_, _, _, _, _),
        );
        class.add_method(
            sel!(openFiles:userData:error:),
            open_files as extern "C-unwind" fn(_, _, _, _, _),
        );
    }
    Some(class.register())
}

fn register_provider() {
    let Some(class) = provider_class() else {
        log::error!("the services provider class could not be made");
        return;
    };
    // SAFETY: plain AppKit calls on the main thread. NSApp keeps its services provider without
    // owning it, so the provider is leaked and lives as long as the app.
    unsafe {
        let provider: Retained<AnyObject> = msg_send![class, new];
        let provider = Retained::into_raw(provider);
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setServicesProvider: provider];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::NSPasteboardWriting;
    use objc2_foundation::ns_string;
    use std::ffi::CString;

    #[test]
    fn the_file_service_preserves_local_paths_and_ignores_other_urls() {
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        let first = NSURL::fileURLWithPath(ns_string!("/tmp/first file #1.txt"));
        let second = NSURL::fileURLWithPath(ns_string!("/tmp/第二.txt"));
        let remote = NSURL::URLWithString(ns_string!("file://example.invalid/remote.txt"))
            .expect("a remote file URL");
        let web =
            NSURL::URLWithString(ns_string!("https://example.invalid/web.txt")).expect("a web URL");
        let records: [&ProtocolObject<dyn NSPasteboardWriting>; 4] = [
            ProtocolObject::from_ref(&*first),
            ProtocolObject::from_ref(&*remote),
            ProtocolObject::from_ref(&*web),
            ProtocolObject::from_ref(&*second),
        ];
        pasteboard.clearContents();
        assert!(pasteboard.writeObjects(&NSArray::from_slice(&records)));
        let paths = pasteboard_files(&pasteboard);
        pasteboard.clearContents();
        let after_clear = pasteboard_files(&pasteboard);
        // SAFETY: this test created the private pasteboard and is finished using it.
        let _: () = unsafe { msg_send![&*pasteboard, releaseGlobally] };
        assert_eq!(
            paths,
            [
                PathBuf::from("/tmp/first file #1.txt"),
                PathBuf::from("/tmp/第二.txt")
            ]
        );
        assert!(after_clear.is_empty());
    }

    /// The provider answers the message `Info.plist.in` declares, and hands the pasteboard's
    /// text on unchanged.
    #[test]
    fn the_service_hands_the_pasteboards_text_on() {
        let plist = include_str!("../../../Info.plist.in");
        assert!(plist.contains("<string>newDocumentWithSelection</string>"));
        assert!(plist.contains("<string>New Tessera Document with Selection</string>"));
        let (texts_tx, mut texts_rx) = futures::channel::mpsc::unbounded::<String>();
        TEXTS.set(texts_tx).expect("the only test that sets it");
        let class = provider_class().expect("the class");
        let text = "café\nline two\n";
        // SAFETY: a private pasteboard of this test, written then read through the method
        // AppKit calls; released at the end.
        unsafe {
            let responds: bool = msg_send![
                class,
                instancesRespondToSelector: sel!(newDocumentWithSelection:userData:error:)
            ];
            assert!(responds);
            let pasteboard: *mut AnyObject =
                msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![pasteboard, clearContents];
            let owned = CString::new(text).expect("text");
            let value: *mut AnyObject =
                msg_send![class!(NSString), stringWithUTF8String: owned.as_ptr()];
            let kind: *mut AnyObject =
                msg_send![class!(NSString), stringWithUTF8String: STRING_TYPE.as_ptr()];
            let written: bool = msg_send![pasteboard, setString: value, forType: kind];
            assert!(written);
            let provider: Retained<AnyObject> = msg_send![class, new];
            let mut error: *mut AnyObject = std::ptr::null_mut();
            new_document_with_selection(
                &provider,
                sel!(newDocumentWithSelection:userData:error:),
                pasteboard,
                std::ptr::null_mut(),
                &mut error,
            );
            assert!(error.is_null());
            let empty: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![empty, clearContents];
            new_document_with_selection(
                &provider,
                sel!(newDocumentWithSelection:userData:error:),
                empty,
                std::ptr::null_mut(),
                &mut error,
            );
            assert!(!error.is_null(), "no text is refused with a message");
            let _: () = msg_send![pasteboard, releaseGlobally];
            let _: () = msg_send![empty, releaseGlobally];
        }
        assert_eq!(texts_rx.try_recv().expect("a text"), text);
        assert!(
            texts_rx.try_recv().is_err(),
            "nothing for the empty pasteboard"
        );
    }
}
