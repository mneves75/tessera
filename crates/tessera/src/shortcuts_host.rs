//! MAC-INT-1: Apple-dispatched actions on the foreground Tessera document.

use std::{slice, str, sync::OnceLock};

use editor::Editor;
use gpui::App;
use npp_core::doc::{self, Applied, Eol};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use smol::channel::{Sender, TrySendError};
use workspace::MultiWorkspace;

static REQUESTS: OnceLock<Sender<Request>> = OnceLock::new();

struct Request {
    ticket: u64,
    action: Action,
}

enum Action {
    Get,
    Set(String),
}

#[repr(u32)]
#[derive(Clone, Copy)]
enum Status {
    NoDocument = 1,
    ReadOnly = 2,
    Unavailable = 3,
    Busy = 4,
}

unsafe extern "C" {
    fn tessera_finish_front_document_intent(
        ticket: u64,
        status: u32,
        bytes: *const u8,
        count: usize,
    );
}

pub(crate) fn init(cx: &mut App) {
    let (sender, receiver) = smol::channel::bounded::<Request>(8);
    if REQUESTS.set(sender).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        while let Ok(Request { ticket, action }) = receiver.recv().await {
            let (status, text) = match cx.update(|cx| act(action, cx)) {
                Ok(text) => (0, text),
                Err(status) => (status as u32, String::new()),
            };
            // SAFETY: This foreground task runs on the main thread. Swift copies the bytes
            // synchronously and uses the ticket to deliver its reply.
            unsafe {
                tessera_finish_front_document_intent(ticket, status, text.as_ptr(), text.len());
            }
        }
    })
    .detach();
}

/// # Safety
/// The caller supplies `count` readable bytes for the duration of the call when nonempty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_submit_front_document_intent(
    ticket: u64,
    action: u32,
    bytes: *const u8,
    count: usize,
) -> u32 {
    let Some(sender) = REQUESTS.get() else {
        return Status::Unavailable as u32;
    };
    if sender.is_full() {
        return Status::Busy as u32;
    }
    let action = match action {
        0 if count == 0 => Action::Get,
        1 if count == 0 => Action::Set(String::new()),
        1 if !bytes.is_null() && count <= isize::MAX as usize => {
            // SAFETY: The caller guarantees the input is valid for the call. The copy in the
            // request owns its text before the function returns.
            let Ok(text) = str::from_utf8(unsafe { slice::from_raw_parts(bytes, count) }) else {
                return Status::Unavailable as u32;
            };
            Action::Set(text.to_owned())
        }
        _ => return Status::Unavailable as u32,
    };
    match sender.try_send(Request { ticket, action }) {
        Ok(()) => 0,
        Err(TrySendError::Full(_)) => Status::Busy as u32,
        Err(TrySendError::Closed(_)) => Status::Unavailable as u32,
    }
}

fn act(action: Action, cx: &mut App) -> Result<String, Status> {
    let main = MainThreadMarker::new().ok_or(Status::Unavailable)?;
    let native_app = NSApplication::sharedApplication(main);
    if !native_app.isActive() || native_app.modalWindow().is_some() {
        return Err(Status::NoDocument);
    }
    let active = cx
        .active_window()
        .and_then(|window| window.downcast::<MultiWorkspace>())
        .ok_or(Status::NoDocument)?;
    active
        .update(cx, |multi, window, cx| {
            if !window.is_window_active() {
                return Err(Status::NoDocument);
            }
            let workspace = multi.workspace().clone();
            if workspace.update(cx, |workspace, cx| workspace.has_active_modal(window, cx)) {
                return Err(Status::NoDocument);
            }
            let editor = workspace
                .read(cx)
                .active_item_as::<Editor>(cx)
                .ok_or(Status::NoDocument)?;
            let editor = editor.read(cx);
            let buffer = editor
                .buffer()
                .read(cx)
                .as_singleton()
                .ok_or(Status::NoDocument)?;
            let documents = crate::documents::global(cx).ok_or(Status::Unavailable)?;
            let (format, read_only) = documents
                .format_of(&buffer, cx)
                .ok_or(Status::Unavailable)?;
            if matches!(action, Action::Set(_)) && (read_only || editor.read_only(cx)) {
                return Err(Status::ReadOnly);
            }
            let format = format.ok_or(Status::Unavailable)?;
            let current = buffer.read(cx);
            let text = current.text();
            let view = doc::view(&text, &format).map_err(|_| Status::Unavailable)?;
            match action {
                Action::Get => Ok(view.text().to_owned()),
                Action::Set(new_text) if view.text() == new_text => Ok(String::new()),
                Action::Set(new_text) => {
                    let snapshot = current.text_snapshot();
                    let applied = Applied::replacing(
                        0..text.len(),
                        &new_text,
                        &format.exceptions,
                        format.eol.unwrap_or(Eol::Unix),
                    );
                    documents
                        .apply_view_edits(&buffer, &snapshot, &format, &applied, cx)
                        .map_err(|_| Status::Unavailable)?;
                    Ok(String::new())
                }
            }
        })
        .map_err(|_| Status::NoDocument)?
}
