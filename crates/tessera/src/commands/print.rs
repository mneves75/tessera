//! File › Print... and Print Now (`NppCommands.cpp:465-471`, `Notepad_plus::filePrint`;
//! docs/spec/06-commands.md, FILE-PRINT-1). The text is `npp_core::print`'s; macOS prints it
//! through AppKit's `NSPrintOperation`, which GPUI does not wrap, on an off-screen `NSTextView` in
//! the editor's font. Print... opens the print panel as a sheet on the window; Print Now prints
//! to the default printer with no panel.

use editor::{Editor, EditorSettings, MultiBufferOffset};
use gpui::{Context, Window};
use settings::Settings as _;
use workspace::Workspace;

#[cfg(not(test))]
use appkit::print;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: a printer (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_FILE_PRINT", "IDM_FILE_PRINTNOW"];

/// One print job.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Job {
    pub title: String,
    pub text: String,
    pub font: String,
    pub size: f64,
    pub show_dialog: bool,
}

#[cfg(test)]
thread_local! {
    /// The jobs the tests' print commands sent, in place of AppKit.
    pub(crate) static PRINTED: std::cell::RefCell<Vec<Job>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let show_dialog = name == "IDM_FILE_PRINT";
    let job = editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let snapshot = editor.display_snapshot(cx);
        let selection = editor.selections.newest::<MultiBufferOffset>(&snapshot);
        let buffer = buffer.read(cx);
        let title = buffer
            .file()
            .map(|file| file.file_name(cx).to_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        let theme = theme_settings::ThemeSettings::get_global(cx);
        Some(Job {
            title,
            text: npp_core::print::printed_text(
                &buffer.text(),
                (selection.start.0, selection.end.0),
                show_dialog,
                EditorSettings::get_global(cx).gutter.line_numbers,
            ),
            font: theme.buffer_font.family.to_string(),
            size: f64::from(f32::from(theme.buffer_font_size(cx))),
            show_dialog,
        })
    });
    if let Some(job) = job {
        print(window, job);
    }
    super::done()
}

#[cfg(test)]
fn print(_: &Window, job: Job) {
    PRINTED.with(|printed| printed.borrow_mut().push(job));
}

#[cfg(not(test))]
mod appkit {
    use std::ffi::c_void;

    use gpui::Window;
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    use super::Job;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        x: f64,
        y: f64,
        size: Size,
    }

    // SAFETY: the layouts of CGSize and CGRect on 64-bit macOS, with their Objective-C names.
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    // SAFETY: as above; CGPoint is two doubles.
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                Size::ENCODING,
            ],
        );
    }

    /// An NSString with `text`'s bytes, NULs included.
    fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
        const NS_UTF8_STRING_ENCODING: usize = 4;
        // SAFETY: NSString copies `text.len()` valid UTF-8 bytes.
        unsafe {
            let string: Allocated<AnyObject> = msg_send![class!(NSString), alloc];
            msg_send![
                string,
                initWithBytes: text.as_ptr().cast::<c_void>(),
                length: text.len(),
                encoding: NS_UTF8_STRING_ENCODING
            ]
        }
    }

    pub(super) fn print(window: &Window, job: Job) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let ns_view = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => std::ptr::null_mut(),
        };
        autoreleasepool(|_| {
            // SAFETY: AppKit calls on the main thread with the argument types their selectors
            // declare; `ns_view` is GPUI's live view for `window`. The print operation retains the
            // text view until it finishes.
            unsafe {
                let Some(text) = ns_string(&job.text) else {
                    return;
                };
                let Some(title) = ns_string(&job.title) else {
                    return;
                };
                let font: Option<Retained<AnyObject>> = match ns_string(&job.font) {
                    Some(name) => msg_send![class!(NSFont), fontWithName: &*name, size: job.size],
                    None => None,
                };
                let font: Option<Retained<AnyObject>> = match font {
                    Some(font) => Some(font),
                    None => msg_send![class!(NSFont), userFixedPitchFontOfSize: job.size],
                };
                let shared: Option<Retained<AnyObject>> =
                    msg_send![class!(NSPrintInfo), sharedPrintInfo];
                let Some(shared) = shared else {
                    return;
                };
                let info: Option<Retained<AnyObject>> = msg_send![&*shared, copy];
                let Some(info) = info else {
                    return;
                };
                // NSPrintingPaginationModeFit across, automatic down; text starts at the top.
                let _: () = msg_send![&*info, setHorizontalPagination: 1isize];
                let _: () = msg_send![&*info, setVerticalPagination: 0isize];
                let _: () = msg_send![&*info, setVerticallyCentered: false];
                let paper: Size = msg_send![&*info, paperSize];
                let left: f64 = msg_send![&*info, leftMargin];
                let right: f64 = msg_send![&*info, rightMargin];
                let frame = Rect {
                    x: 0.0,
                    y: 0.0,
                    size: Size {
                        width: (paper.width - left - right).max(72.0),
                        height: 1.0,
                    },
                };
                let view: Allocated<AnyObject> = msg_send![class!(NSTextView), alloc];
                let view: Option<Retained<AnyObject>> = msg_send![view, initWithFrame: frame];
                let Some(view) = view else {
                    return;
                };
                let _: () = msg_send![&*view, setString: &*text];
                if let Some(font) = &font {
                    let _: () = msg_send![&*view, setFont: &**font];
                }
                let black: Option<Retained<AnyObject>> = msg_send![class!(NSColor), blackColor];
                if let Some(black) = &black {
                    let _: () = msg_send![&*view, setTextColor: &**black];
                }
                let _: () = msg_send![&*view, setDrawsBackground: false];
                let _: () = msg_send![&*view, setHorizontallyResizable: false];
                let _: () = msg_send![&*view, setVerticallyResizable: true];
                let _: () = msg_send![&*view, sizeToFit];
                let operation: Option<Retained<AnyObject>> = msg_send![
                    class!(NSPrintOperation),
                    printOperationWithView: &*view,
                    printInfo: &*info
                ];
                let Some(operation) = operation else {
                    return;
                };
                let _: () = msg_send![&*operation, setJobTitle: &*title];
                let _: () = msg_send![&*operation, setShowsPrintPanel: job.show_dialog];
                let _: () = msg_send![&*operation, setShowsProgressPanel: job.show_dialog];
                let ns_window: *mut AnyObject = if ns_view.is_null() {
                    std::ptr::null_mut()
                } else {
                    msg_send![ns_view, window]
                };
                match ns_window.as_ref() {
                    // A sheet: GPUI's event loop keeps running while the panel is up.
                    Some(ns_window) => {
                        let _: () = msg_send![
                            &*operation,
                            runOperationModalForWindow: ns_window,
                            delegate: std::ptr::null_mut::<AnyObject>(),
                            didRunSelector: None::<objc2::runtime::Sel>,
                            contextInfo: std::ptr::null_mut::<c_void>()
                        ];
                    }
                    None => {
                        let _: bool = msg_send![&*operation, runOperation];
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use gpui::VisualTestContext;

    use super::*;
    use crate::commands::edit::tests::{editor_window, send, set_marked};

    /// Print... prints the selection when there is one; Print Now always prints the whole
    /// document, each line numbered while line numbers show (`Printer.cpp:59-64`, 200-219,
    /// 325-328).
    #[gpui::test]
    async fn print_takes_the_selection_and_print_now_the_document(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "one\nt«woˇ»\nthree", cx);
        send("IDM_FILE_PRINT", &workspace, cx);
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let jobs = PRINTED.with(|printed| printed.take());
        let texts: Vec<(&str, bool)> = jobs
            .iter()
            .map(|job| (job.text.as_str(), job.show_dialog))
            .collect();
        assert_eq!(
            texts,
            [("2  wo", true), ("1  one\n2  two\n3  three", false)]
        );
        assert_eq!(jobs[0].title, "Untitled");
    }
}
