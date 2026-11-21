//! MAC-SVC-1: the "New Tessera Document with Selection" service. `Info.plist.in` declares it
//! (`NSServices`, message `newDocumentWithSelection`); AppKit calls the provider registered here
//! with the pasteboard the service was given, and its text opens as a new untitled document, the
//! way `tessera -` opens standard input (`cli_server::untitled`). MAC-INT-2's "New Tessera
//! document with text" intent performs this service.

use std::ffi::CStr;
use std::sync::{Arc, OnceLock};

use futures::channel::mpsc::UnboundedSender;
use gpui::App;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use workspace::AppState;

static TEXTS: OnceLock<UnboundedSender<String>> = OnceLock::new();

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
    if !error.is_null() {
        // SAFETY: AppKit's out-parameter for an autoreleased NSString describing the failure.
        unsafe {
            let message: *mut AnyObject =
                msg_send![class!(NSString), stringWithUTF8String: failure.as_ptr()];
            *error = message;
        }
    }
}

/// Registers the provider and opens each text it is given in the front window. Call once, after
/// the app has finished launching.
pub fn start(app_state: Arc<AppState>, cx: &mut App) {
    let (texts_tx, mut texts_rx) = futures::channel::mpsc::unbounded::<String>();
    if TEXTS.set(texts_tx).is_err() {
        return;
    }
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
    use std::ffi::CString;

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
