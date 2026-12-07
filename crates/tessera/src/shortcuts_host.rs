//! MAC-INT-1: Apple-dispatched actions on the foreground Tessera document.

use std::{slice, str, sync::OnceLock};

use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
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
    GetEntire,
    SetEntire(String),
    GetSelection,
    GetSelectionOrEntire,
    SetSelection(String),
    SetSelectionRange(usize, usize),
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
/// The caller must guarantee that when `count > 0`, `bytes` is valid for reading `count` bytes
/// for the duration of this call.
unsafe fn read_utf8_payload(bytes: *const u8, count: usize) -> Option<String> {
    if count == 0 {
        return Some(String::new());
    }
    if bytes.is_null() || count > isize::MAX as usize {
        return None;
    }
    // SAFETY: Caller guarantees `bytes` is readable for `count` bytes during the FFI call.
    let slice = unsafe { slice::from_raw_parts(bytes, count) };
    str::from_utf8(slice).ok().map(str::to_owned)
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
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: Caller upholds the `tessera_submit_front_document_intent` safety contract.
        unsafe { submit_front_document_intent(ticket, action, bytes, count) }
    }))
    .unwrap_or(Status::Unavailable as u32)
}

/// # Safety
/// The caller supplies `count` readable bytes for the duration of the call when nonempty.
unsafe fn submit_front_document_intent(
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
    // SAFETY: Our caller guarantees `bytes` is readable for `count` bytes for this call.
    let payload = || unsafe { read_utf8_payload(bytes, count) };
    let action = match action {
        0 if count == 0 => Action::GetEntire,
        1 => match payload() {
            Some(text) => Action::SetEntire(text),
            None => return Status::Unavailable as u32,
        },
        2 if count == 0 => Action::GetSelection,
        3 if count == 0 => Action::GetSelectionOrEntire,
        4 => match payload() {
            Some(text) => Action::SetSelection(text),
            None => return Status::Unavailable as u32,
        },
        5 => {
            let Some(spec) = payload() else {
                return Status::Unavailable as u32;
            };
            let Some((s, l)) = spec.split_once(':') else {
                return Status::Unavailable as u32;
            };
            let (Ok(start), Ok(length)) = (s.parse::<usize>(), l.parse::<usize>()) else {
                return Status::Unavailable as u32;
            };
            Action::SetSelectionRange(start, length)
        }
        _ => return Status::Unavailable as u32,
    };
    match sender.try_send(Request { ticket, action }) {
        Ok(()) => 0,
        Err(TrySendError::Full(_)) => Status::Busy as u32,
        Err(TrySendError::Closed(_)) => Status::Unavailable as u32,
    }
}

fn clamp_char_boundary(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte_idx, _)| byte_idx)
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
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .ok_or(Status::NoDocument)?;
            let documents = crate::documents::global(cx).ok_or(Status::Unavailable)?;
            let (format, read_only) = documents
                .format_of(&buffer, cx)
                .ok_or(Status::Unavailable)?;
            let is_write = matches!(action, Action::SetEntire(_) | Action::SetSelection(_));
            if is_write && (read_only || editor.read(cx).read_only(cx)) {
                return Err(Status::ReadOnly);
            }
            let format = format.ok_or(Status::Unavailable)?;
            let (text, snapshot) = {
                let current = buffer.read(cx);
                (current.text(), current.text_snapshot())
            };
            let view = doc::view(&text, &format).map_err(|_| Status::Unavailable)?;
            let sel_range = editor.update(cx, |ed, cx| {
                let display = ed.display_snapshot(cx);
                let sel = ed.selections.newest::<MultiBufferOffset>(&display);
                let start = sel.start.0.min(text.len());
                let end = sel.end.0.min(text.len());
                start.min(end)..start.max(end)
            });
            let sel_view_start = view.to_view(sel_range.start).min(view.text().len());
            let sel_view_end = view.to_view(sel_range.end).min(view.text().len());
            let sel_view_text = view
                .text()
                .get(sel_view_start..sel_view_end)
                .unwrap_or_default();
            match action {
                Action::GetEntire => Ok(view.text().to_owned()),
                Action::GetSelection => Ok(sel_view_text.to_owned()),
                Action::GetSelectionOrEntire => {
                    if sel_range.is_empty() {
                        Ok(view.text().to_owned())
                    } else {
                        Ok(sel_view_text.to_owned())
                    }
                }
                Action::SetEntire(new_text) if view.text() == new_text => Ok(String::new()),
                Action::SetEntire(new_text) => {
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
                Action::SetSelection(new_text) => {
                    let applied = Applied::replacing(
                        sel_range,
                        &new_text,
                        &format.exceptions,
                        format.eol.unwrap_or(Eol::Unix),
                    );
                    documents
                        .apply_view_edits(&buffer, &snapshot, &format, &applied, cx)
                        .map_err(|_| Status::Unavailable)?;
                    Ok(String::new())
                }
                Action::SetSelectionRange(start_chars, len_chars) => {
                    let view_text = view.text();
                    let start_view = clamp_char_boundary(view_text, start_chars);
                    let end_view =
                        clamp_char_boundary(view_text, start_chars.saturating_add(len_chars));
                    let start_byte = view.to_lf(start_view).min(text.len());
                    let end_byte = view.to_lf(end_view).min(text.len());
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(
                            SelectionEffects::scroll(Autoscroll::fit()),
                            window,
                            cx,
                            |s| {
                                s.select_ranges([
                                    MultiBufferOffset(start_byte)..MultiBufferOffset(end_byte)
                                ]);
                            },
                        );
                    });
                    Ok(String::new())
                }
            }
        })
        .map_err(|_| Status::NoDocument)?
}
