//! The system's Quit Apple Event (the Dock's Quit, AppleScript `quit`, logout) asks about unsaved
//! documents as ⌘Q does. AppKit's own handler calls `terminate:` at once and GPUI implements no
//! `applicationShouldTerminate:`, so without this the event ends the app past Tessera's question
//! and the edits are lost. ⌘Q and File > Exit call `terminate:` themselves, never this event.

use std::sync::OnceLock;

use futures::channel::mpsc::UnboundedSender;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};

static REQUESTS: OnceLock<UnboundedSender<()>> = OnceLock::new();

/// `kCoreEventClass` and `kAEQuitApplication`, FourCharCodes from `AEDataModel.h`.
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const QUIT_APPLICATION: u32 = u32::from_be_bytes(*b"quit");

extern "C-unwind" fn handle_quit(_: &AnyObject, _: Sel, _: *mut AnyObject, _: *mut AnyObject) {
    if let Some(requests) = REQUESTS.get()
        && requests.unbounded_send(()).is_err()
    {
        log::error!("quit request arrived after the app stopped listening");
    }
}

/// Each Quit event becomes one message on `requests`. Call once, after the app has finished
/// launching: AppKit installs its own handler while launching and would replace this one.
pub fn route_to(requests: UnboundedSender<()>) {
    if REQUESTS.set(requests).is_err() {
        return;
    }
    let Some(mut class) = ClassBuilder::new(c"TesseraQuitEventHandler", class!(NSObject)) else {
        log::error!("quit event handler class already registered");
        return;
    };
    // SAFETY: the method matches `handleQuit:withReplyEvent:`'s Objective-C signature
    // (self, _cmd, NSAppleEventDescriptor *, NSAppleEventDescriptor *) -> void.
    unsafe {
        class.add_method(
            sel!(handleQuit:withReplyEvent:),
            handle_quit as extern "C-unwind" fn(_, _, _, _),
        );
    }
    let class = class.register();
    // SAFETY: plain Foundation calls on the main thread. The Apple Event manager does not retain
    // its handler, so the handler is leaked and lives as long as the app.
    unsafe {
        let handler: Retained<AnyObject> = msg_send![class, new];
        let handler = Retained::into_raw(handler);
        let manager: *mut AnyObject =
            msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let _: () = msg_send![
            manager,
            setEventHandler: handler,
            andSelector: sel!(handleQuit:withReplyEvent:),
            forEventClass: CORE_EVENT_CLASS,
            andEventID: QUIT_APPLICATION
        ];
    }
}
