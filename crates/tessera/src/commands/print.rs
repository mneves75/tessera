//! File › Print... and Print Now (`NppCommands.cpp:465-471`, `Notepad_plus::filePrint`;
//! docs/spec/06-commands.md, FILE-PRINT-1). The text is `npp_core::print`'s; macOS prints it
//! through AppKit's `NSPrintOperation`, which GPUI does not wrap, on an off-screen `NSTextView` in
//! the editor's font. Print... opens the print panel as a sheet on the window; Print Now prints
//! to the default printer with no panel.

use std::ops::Range;
use std::sync::Arc;

use editor::{Editor, EditorSettings, MultiBufferOffset};
use gpui::{Context, Window};
use npp_core::formats::langs::LangType;
use npp_core::print::{Printed, Settings};
use settings::Settings as _;
use workspace::Workspace;

#[cfg(not(test))]
use appkit::{Faces, print};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: a printer (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_FILE_PRINT", "IDM_FILE_PRINTNOW"];

/// How a stretch of the printed text is painted (`printOption`, FILE-PRINT-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Paint {
    pub fore: [u8; 3],
    pub back: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// Paint ranges, in text order.
type Paints = Vec<(Range<usize>, Paint)>;

/// One print job.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Job {
    pub title: String,
    pub text: String,
    /// Exact UTF-16 code units of `text`, built off the main thread so `NSString` preserves a
    /// leading U+FEFF and matches every range in `paints` and `breaks`.
    pub utf16: Vec<u16>,
    pub font: String,
    pub size: f64,
    pub show_dialog: bool,
    /// The header's and the footer's left, middle and right parts, expanded but for the page
    /// number (FILE-PRINT-2).
    pub header: [String; 3],
    pub footer: [String; 3],
    /// How each stretch of `text` prints, as UTF-16 ranges, ascending and apart.
    pub paints: Vec<(Range<usize>, Paint)>,
    /// Where a form feed starts a page, as UTF-16 offsets into `text`.
    pub breaks: Vec<usize>,
    /// config.xml's other print options: fonts and margins.
    pub settings: npp_core::print::Settings,
}

struct PrintInput {
    title: String,
    document: String,
    selection: (usize, usize),
    show_dialog: bool,
    line_numbers: bool,
    form_feed: bool,
    header: [String; 3],
    footer: [String; 3],
    font_regular: String,
    font_plain_bold: String,
    size: f64,
    settings: Settings,
    defaults: Arc<crate::highlight::Defaults>,
    dark: bool,
    default_colours: (u32, u32),
    large: bool,
    lang: (LangType, String),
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
    let Some(input) = capture_input(name, workspace, cx) else {
        return super::done();
    };
    // FILE-PRINT-1: the fonts come from AppKit's font manager on the main thread; the job and
    // its attributed string are built off it, and only the print panel runs back on it.
    let faces = Faces::for_input(&input);
    let task = cx.background_executor().spawn(async move {
        let job = build_job(input);
        let styled = faces.style(&job);
        (job, styled)
    });
    cx.spawn_in(window, async move |_, cx| {
        let (job, styled) = task.await;
        let _ = cx.update(|window, _| print(Some(window), job, styled));
        Ok(())
    })
}

/// File > Print Now for `-quickPrint` (`NPPM_INTERNAL_PRNTANDQUIT`, `NppBigSwitch.cpp:800-805`):
/// printed with no window to hang a sheet on, so it returns once the job is spooled, as
/// Notepad++'s `filePrint(false)` does before the File > Exit it posts next.
pub(crate) fn print_now_and_wait(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    if let Some(input) = capture_input("IDM_FILE_PRINTNOW", workspace, cx) {
        let faces = Faces::for_input(&input);
        let job = build_job(input);
        let styled = faces.style(&job);
        print(None, job, styled);
    }
}

fn resolve_print_font(family: &str, weight: gpui::FontWeight) -> String {
    let css = weight.0.round().clamp(100.0, 900.0) as u16;
    if css != 400
        && let Some(postscript) = crate::themes::postscript_for_family_weight(family, css, false)
    {
        return postscript;
    }
    family.to_owned()
}

/// Captures the main-thread editor and theme state so formatting, lexing, run merging, and UTF-16
/// encoding run off the main thread.
fn capture_input(
    name: &str,
    workspace: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<PrintInput> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let show_dialog = name == "IDM_FILE_PRINT";
    let (header, footer) = header_and_footer(workspace, cx);
    let settings = cx
        .try_global::<crate::preferences::Preferences>()
        .map_or_else(Settings::default, |preferences| {
            Settings::from_config(&preferences.config)
        });
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let snapshot = editor.display_snapshot(cx);
        let selection = editor.selections.newest::<MultiBufferOffset>(&snapshot);
        let id = buffer.entity_id();
        let buffer = buffer.read(cx);
        let title = buffer
            .file()
            .map(|file| file.file_name(cx).to_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        let theme = theme_settings::ThemeSettings::get_global(cx);
        let family = theme.buffer_font.family.as_ref();
        let font_regular = resolve_print_font(family, theme.buffer_font.weight);
        let font_plain_bold = resolve_print_font(family, crate::highlight::default_face_weight(cx));
        let (defaults, dark) = crate::highlight::current(cx);
        let default_colours = crate::highlight::default_colours(cx);
        let large = crate::documents::global(cx).is_some_and(|documents| documents.is_large(id));
        let lang =
            crate::highlight::document_language(id, cx).unwrap_or((LangType::Text, String::new()));
        Some(PrintInput {
            title,
            document: buffer.text(),
            selection: (selection.start.0, selection.end.0),
            show_dialog,
            line_numbers: EditorSettings::get_global(cx).gutter.line_numbers
                && settings.line_numbers,
            form_feed: settings.form_feed,
            header,
            footer,
            font_regular,
            font_plain_bold,
            size: f64::from(f32::from(theme.buffer_font_size(cx))),
            settings,
            defaults,
            dark,
            default_colours,
            large,
            lang,
        })
    })
}

fn build_job(input: PrintInput) -> Job {
    let printed = npp_core::print::printed(
        &input.document,
        input.selection,
        input.show_dialog,
        input.line_numbers,
        input.form_feed,
    );
    let (paints, plain_bold) = paints(&printed, &input);
    let font = if plain_bold {
        input.font_plain_bold
    } else {
        input.font_regular
    };
    let (paints, breaks, utf16) = in_utf16(&printed, paints);
    Job {
        title: input.title,
        text: printed.text,
        utf16,
        font,
        size: input.size,
        show_dialog: input.show_dialog,
        header: input.header,
        footer: input.footer,
        paints,
        breaks,
        settings: input.settings,
    }
}

fn push_paint(paints: &mut Vec<(Range<usize>, Paint)>, range: Range<usize>, paint: Paint) {
    if range.start >= range.end {
        return;
    }
    if let Some((last_range, last_paint)) = paints.last_mut()
        && last_range.end == range.start
        && *last_paint == paint
    {
        last_range.end = range.end;
        return;
    }
    paints.push((range, paint));
}

fn coalesce_paints(paints: Vec<(Range<usize>, Paint)>) -> Vec<(Range<usize>, Paint)> {
    let mut merged = Vec::with_capacity(paints.len());
    for (range, paint) in paints {
        push_paint(&mut merged, range, paint);
    }
    merged
}

/// The style each printed byte has on screen (the Lexilla styles of STYLE-PAINT-1, the Default
/// Style for a document in large-file mode or with no lexer, the line-number style for numbers),
/// in `mode`'s colours (`SCI_SETPRINTCOLOURMODE`, `Printer.cpp:333`), as merged byte ranges of
/// `printed.text`, plus whether Default Style has its explicit `bold` bit set.
fn paints(printed: &Printed, input: &PrintInput) -> (Vec<(Range<usize>, Paint)>, bool) {
    let rgb = |colour: u32| {
        let [_, r, g, b] = colour.to_be_bytes();
        [r, g, b]
    };
    let (fore, back) = (rgb(input.default_colours.0), rgb(input.default_colours.1));
    let stylers = if input.dark {
        &input.defaults.dark
    } else {
        &input.defaults.light
    };
    let (lang, user_name) = &input.lang;
    let user = (*lang == LangType::User)
        .then(|| npp_core::udl::find(&input.defaults.udls, user_name))
        .flatten();
    let mut lexed = (!input.large)
        .then(|| {
            crate::highlight::Lexed::new(
                *lang,
                input.document.as_bytes(),
                &input.defaults.langs,
                stylers,
                user,
                input.defaults.params,
            )
            .ok()
        })
        .flatten();
    let mode = input.settings.colour;
    let paint = |highlight: Option<npp_core::view_style::Highlight>, line_number: bool| {
        let (style_fore, style_back) = highlight.map_or((fore, back), |highlight| {
            (highlight.fg, highlight.bg.unwrap_or(back))
        });
        let (fore, back) = mode.paint(style_fore, style_back, line_number);
        Paint {
            fore,
            back,
            bold: highlight.is_some_and(|highlight| highlight.bold),
            italic: highlight.is_some_and(|highlight| highlight.italic),
            underline: highlight.is_some_and(|highlight| highlight.underline),
        }
    };
    // STYLE_LINENUMBER (33) and STYLE_DEFAULT (32).
    let number = paint(lexed.as_ref().map(|lexed| lexed.highlight(33)), true);
    let plain = paint(lexed.as_ref().map(|lexed| lexed.highlight(32)), false);
    let mut paints: Vec<(Range<usize>, Paint)> = printed
        .numbers
        .iter()
        .map(|range| (range.clone(), number))
        .chain(printed.symbols.iter().map(|range| (range.clone(), plain)))
        .collect();
    for (piece, source) in &printed.pieces {
        let runs = lexed
            .as_mut()
            .and_then(|lexed| lexed.runs(*source..*source + piece.len()).ok())
            .unwrap_or_default();
        let mut at = piece.start;
        for (run, style) in runs {
            let start = (piece.start + run.start.saturating_sub(*source)).clamp(at, piece.end);
            let end = (piece.start + run.end.saturating_sub(*source)).clamp(start, piece.end);
            if start > at {
                push_paint(&mut paints, at..start, plain);
            }
            if end > start {
                let highlight = lexed.as_ref().map(|lexed| lexed.highlight(style));
                push_paint(&mut paints, start..end, paint(highlight, false));
            }
            at = end;
        }
        if at < piece.end {
            push_paint(&mut paints, at..piece.end, plain);
        }
    }
    paints.sort_by_key(|(range, _)| range.start);
    (coalesce_paints(paints), plain.bold)
}

/// `paints`, `printed.breaks`, and `printed.text` as UTF-16 code units matching AppKit's
/// `initWithCharacters:length:`.
fn in_utf16(printed: &Printed, paints: Paints) -> (Paints, Vec<usize>, Vec<u16>) {
    let mut offsets: Vec<usize> = paints
        .iter()
        .flat_map(|(range, _)| [range.start, range.end])
        .chain(printed.breaks.iter().copied())
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    let mut units = Vec::with_capacity(offsets.len());
    let (mut byte, mut unit) = (0, 0);
    for offset in &mut offsets {
        // An offset inside a character counts from that character's start.
        while !printed.text.is_char_boundary(*offset) {
            *offset -= 1;
        }
        let offset = *offset;
        unit += printed.text[byte..offset].encode_utf16().count();
        byte = offset;
        units.push(unit);
    }
    let at = |mut offset: usize| {
        while !printed.text.is_char_boundary(offset) {
            offset -= 1;
        }
        units[offsets.binary_search(&offset).unwrap_or(0)]
    };
    let merged = coalesce_paints(
        paints
            .into_iter()
            .map(|(range, paint)| (at(range.start)..at(range.end), paint))
            .collect(),
    );
    let breaks = printed.breaks.iter().map(|&offset| at(offset)).collect();
    let utf16: Vec<u16> = printed.text.encode_utf16().collect();
    (merged, breaks, utf16)
}

/// `config.xml`'s `<GUIConfig name="Print">` header and footer parts as `doPrint` expands them
/// (`Printer.cpp:260-320`), with the active document's Run variables.
fn header_and_footer(
    workspace: &Workspace,
    cx: &mut Context<Workspace>,
) -> ([String; 3], [String; 3]) {
    let parts = |names: [&str; 3], cx: &Context<Workspace>| {
        names.map(|name| {
            cx.try_global::<crate::preferences::Preferences>()
                .and_then(|preferences| preferences.config.value("Print", Some(name)))
                .unwrap_or_default()
                .to_owned()
        })
    };
    let header = parts(["headerLeft", "headerMiddle", "headerRight"], cx);
    let footer = parts(["footerLeft", "footerMiddle", "footerRight"], cx);
    if header.iter().chain(&footer).all(String::is_empty) {
        return (header, footer);
    }
    let values = super::edit::run_values(workspace, cx);
    let moment = super::edit::print_moment();
    let expand = |part: &String| npp_core::print::expand_part(part, &moment, |var| values.get(var));
    (header.each_ref().map(expand), footer.each_ref().map(expand))
}

/// The tests print no page: they take the job, and test AppKit's half on its own.
#[cfg(test)]
struct Faces;

#[cfg(test)]
struct Styled;

#[cfg(test)]
impl Faces {
    fn for_input(_: &PrintInput) -> Self {
        Self
    }

    fn style(&self, _: &Job) -> Styled {
        Styled
    }
}

#[cfg(test)]
fn print(_: Option<&Window>, job: Job, _: Styled) {
    PRINTED.with(|printed| printed.borrow_mut().push(job));
}

#[cfg_attr(test, allow(dead_code))]
mod appkit {
    use std::collections::HashMap;
    use std::ffi::c_void;

    use gpui::Window;
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    use super::{Job, Paint, PrintInput};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    // SAFETY: the layout of CGPoint on 64-bit macOS, with its Objective-C name.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    /// The key of the six header and footer parts a print view holds (an `NSArray`).
    static PARTS: u8 = 0;
    /// The key of the header's and the footer's fonts (an `NSArray` of two `NSFont`s).
    static FONTS: u8 = 1;
    /// The key of the form feeds' page starts (an `NSData` of native `usize` UTF-16 offsets).
    static BREAKS: u8 = 2;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSFontAttributeName: &'static AnyObject;
        static NSForegroundColorAttributeName: &'static AnyObject;
        static NSBackgroundColorAttributeName: &'static AnyObject;
        static NSUnderlineStyleAttributeName: &'static AnyObject;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TextRange {
        location: usize,
        length: usize,
    }

    // SAFETY: the layout of NSRange on 64-bit macOS, with its Objective-C name.
    unsafe impl Encode for TextRange {
        const ENCODING: Encoding =
            Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }

    // SAFETY: a pointer to an NSRange.
    unsafe impl objc2::encode::RefEncode for TextRange {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
    }

    /// The NSTextView subclass that draws the header and footer on each page in
    /// `drawPageBorderWithSize:` and ends a page at a form feed in `adjustPageHeightNew:…`.
    fn print_view_class() -> &'static objc2::runtime::AnyClass {
        use std::sync::OnceLock;
        static CLASS: OnceLock<&'static objc2::runtime::AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder =
                objc2::runtime::ClassBuilder::new(c"TesseraPrintView", class!(NSTextView))
                    .expect("TesseraPrintView is registered once");
            // SAFETY: the three methods have the argument and return types their selectors
            // declare in NSView.
            unsafe {
                builder.add_method(
                    objc2::sel!(drawPageBorderWithSize:),
                    draw_page_border
                        as extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel, Size),
                );
                builder.add_method(
                    objc2::sel!(adjustPageHeightNew:top:bottom:limit:),
                    adjust_page_height
                        as extern "C-unwind" fn(
                            *mut AnyObject,
                            objc2::runtime::Sel,
                            *mut f64,
                            f64,
                            f64,
                            f64,
                        ),
                );
                builder.add_method(
                    objc2::sel!(heightAdjustLimit),
                    height_adjust_limit
                        as extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel) -> f64,
                );
            }
            builder.register()
        })
    }

    /// A page may end anywhere on it, so a form feed near its top still ends it.
    extern "C-unwind" fn height_adjust_limit(_: *mut AnyObject, _: objc2::runtime::Sel) -> f64 {
        1.0
    }

    /// NSTextView's own end of the page (a whole line), moved up to the first form feed's line
    /// below the page's top (`Printer.cpp:410-435`).
    extern "C-unwind" fn adjust_page_height(
        this: *mut AnyObject,
        _: objc2::runtime::Sel,
        new_bottom: *mut f64,
        top: f64,
        bottom: f64,
        limit: f64,
    ) {
        // SAFETY: AppKit calls this while paginating, on the main thread, with a valid
        // `new_bottom`; the breaks are the NSData `print` set on the view.
        unsafe {
            let Some(view) = this.as_ref() else {
                return;
            };
            let _: () = msg_send![
                super(view, class!(NSTextView)),
                adjustPageHeightNew: new_bottom,
                top: top,
                bottom: bottom,
                limit: limit
            ];
            let data = objc2::ffi::objc_getAssociatedObject(this, (&raw const BREAKS).cast());
            let Some(data) = data.as_ref() else {
                return;
            };
            let length: usize = msg_send![data, length];
            let bytes: *const usize = msg_send![data, bytes];
            if bytes.is_null() || new_bottom.is_null() {
                return;
            }
            let breaks = std::slice::from_raw_parts(bytes, length / size_of::<usize>());
            let layout: *mut AnyObject = msg_send![view, layoutManager];
            let Some(layout) = layout.as_ref() else {
                return;
            };
            let origin: Point = msg_send![view, textContainerOrigin];
            for &at in breaks {
                let glyph: usize = msg_send![layout, glyphIndexForCharacterAtIndex: at];
                let line: Rect = msg_send![
                    layout,
                    lineFragmentRectForGlyphAtIndex: glyph,
                    effectiveRange: std::ptr::null_mut::<TextRange>()
                ];
                let y = line.y + origin.y;
                if y > top + 0.5 && y < *new_bottom {
                    *new_bottom = y;
                    break;
                }
            }
        }
    }

    /// A font's line height, as `tmHeight + tmExternalLeading` (`Printer.cpp:146-147`).
    ///
    /// # Safety
    /// `font` is an NSFont; call on the main thread.
    unsafe fn line_height(font: &AnyObject) -> f64 {
        // SAFETY: as the function's contract says.
        unsafe {
            let ascender: f64 = msg_send![font, ascender];
            let descender: f64 = msg_send![font, descender];
            let leading: f64 = msg_send![font, leading];
            ascender - descender + leading
        }
    }

    /// `doPrint`'s header and footer (`Printer.cpp:344-470`): in the band between the margin and
    /// the text, each part in its font, black; left parts 5 points in from the text's left edge,
    /// middle parts centered on it, right parts ending at its right edge; a line under the header
    /// a quarter line above the text, and one over the footer a quarter line below it.
    extern "C-unwind" fn draw_page_border(
        this: *mut AnyObject,
        _: objc2::runtime::Sel,
        size: Size,
    ) {
        // SAFETY: AppKit calls this while printing, on the main thread, inside a print
        // operation; the parts and fonts are the NSArrays `print` set on the view.
        unsafe {
            let parts = objc2::ffi::objc_getAssociatedObject(this, (&raw const PARTS).cast());
            let fonts = objc2::ffi::objc_getAssociatedObject(this, (&raw const FONTS).cast());
            let operation: *mut AnyObject = msg_send![class!(NSPrintOperation), currentOperation];
            let (Some(parts), Some(fonts), Some(operation)) =
                (parts.as_ref(), fonts.as_ref(), operation.as_ref())
            else {
                return;
            };
            let page: isize = msg_send![operation, currentPage];
            let info: *mut AnyObject = msg_send![operation, printInfo];
            let Some(info) = info.as_ref() else {
                return;
            };
            let top: f64 = msg_send![info, topMargin];
            let bottom: f64 = msg_send![info, bottomMargin];
            let left: f64 = msg_send![info, leftMargin];
            let right: f64 = msg_send![info, rightMargin];
            let black: *mut AnyObject = msg_send![class!(NSColor), blackColor];
            let Some(black) = black.as_ref() else {
                return;
            };
            let mut present = [false; 2];
            for index in 0..6usize {
                let part: *mut AnyObject = msg_send![parts, objectAtIndex: index];
                let font: *mut AnyObject = msg_send![fonts, objectAtIndex: index / 3];
                let (Some(part), Some(font)) = (part.as_ref(), font.as_ref()) else {
                    continue;
                };
                let utf8: *const std::ffi::c_char = msg_send![part, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                let text = std::ffi::CStr::from_ptr(utf8).to_string_lossy();
                if text.is_empty() {
                    continue;
                }
                present[index / 3] = true;
                let page = usize::try_from(page).unwrap_or(1);
                let Some(text) = ns_string(&npp_core::print::on_page(&text, page)) else {
                    continue;
                };
                let Some(attributes) = dictionary(&[
                    (NSFontAttributeName, font),
                    (NSForegroundColorAttributeName, black),
                ]) else {
                    continue;
                };
                let extent: Size = msg_send![&*text, sizeWithAttributes: &*attributes];
                let x = match index % 3 {
                    0 => left + 5.0,
                    1 => left + (size.width - left - right - extent.width) / 2.0,
                    _ => size.width - right - extent.width,
                };
                let height = line_height(font);
                // The view is flipped: y grows down the page.
                let y = if index < 3 {
                    top - height / 2.0 - extent.height
                } else {
                    size.height - bottom + height / 2.0
                };
                let _: () =
                    msg_send![&*text, drawAtPoint: Point { x, y }, withAttributes: &*attributes];
            }
            for (index, present) in present.into_iter().enumerate() {
                let font: *mut AnyObject = msg_send![fonts, objectAtIndex: index];
                let (true, Some(font)) = (present, font.as_ref()) else {
                    continue;
                };
                let quarter = line_height(font) / 4.0;
                let y = if index == 0 {
                    top - quarter
                } else {
                    size.height - bottom + quarter
                };
                let _: () = msg_send![black, set];
                let _: () = msg_send![
                    class!(NSBezierPath),
                    strokeLineFromPoint: Point { x: left, y },
                    toPoint: Point { x: size.width - right, y }
                ];
            }
        }
    }

    /// An NSDictionary of `pairs`.
    ///
    /// # Safety
    /// Keys and values are live objects that no other thread mutates.
    unsafe fn dictionary(pairs: &[(&AnyObject, &AnyObject)]) -> Option<Retained<AnyObject>> {
        let keys: Vec<*const AnyObject> = pairs.iter().map(|(key, _)| *key as *const _).collect();
        let values: Vec<*const AnyObject> =
            pairs.iter().map(|(_, value)| *value as *const _).collect();
        // SAFETY: as the function's contract says; the dictionary copies the pointers.
        unsafe {
            msg_send![
                class!(NSDictionary),
                dictionaryWithObjects: values.as_ptr(),
                forKeys: keys.as_ptr(),
                count: pairs.len()
            ]
        }
    }

    /// The font named `name` at `size`, the system font when there is none, with `bold` and
    /// `italic` traits.
    ///
    /// # Safety
    /// Call on the main thread.
    unsafe fn styled_font(
        name: &str,
        size: f64,
        bold: bool,
        italic: bool,
    ) -> Option<Retained<AnyObject>> {
        // SAFETY: AppKit calls with the argument types their selectors declare.
        unsafe {
            let named: Option<Retained<AnyObject>> = match ns_string(name) {
                Some(name) => msg_send![class!(NSFont), fontWithName: &*name, size: size],
                None => None,
            };
            let mut font = match named {
                Some(font) => font,
                None => msg_send![class!(NSFont), systemFontOfSize: size],
            };
            let manager: *mut AnyObject = msg_send![class!(NSFontManager), sharedFontManager];
            if let Some(manager) = manager.as_ref() {
                // NSItalicFontMask 1, NSBoldFontMask 2.
                for (on, trait_mask) in [(bold, 2usize), (italic, 1usize)] {
                    if on {
                        let converted: Option<Retained<AnyObject>> =
                            msg_send![manager, convertFont: &*font, toHaveTrait: trait_mask];
                        if let Some(converted) = converted {
                            font = converted;
                        }
                    }
                }
            }
            Some(font)
        }
    }

    /// An NSColor of `[r, g, b]` in sRGB, an immutable object.
    ///
    /// # Safety
    /// AppKit is loaded.
    unsafe fn colour([r, g, b]: [u8; 3]) -> Option<Retained<AnyObject>> {
        let channel = |c: u8| f64::from(c) / 255.0;
        // SAFETY: as the function's contract says.
        unsafe {
            msg_send![
                class!(NSColor),
                colorWithSRGBRed: channel(r),
                green: channel(g),
                blue: channel(b),
                alpha: 1.0f64
            ]
        }
    }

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

    /// An NSString from UTF-16 code units, preserving a leading U+FEFF as in the editor.
    fn ns_string_utf16(units: &[u16]) -> Option<Retained<AnyObject>> {
        // SAFETY: `units` is a valid UTF-16 slice of length `units.len()`.
        unsafe {
            let string: Allocated<AnyObject> = msg_send![class!(NSString), alloc];
            msg_send![string, initWithCharacters: units.as_ptr(), length: units.len()]
        }
    }

    /// A font a job may print in, and its regular, bold, italic and bold italic faces (index
    /// `bold | italic << 1`).
    struct Face {
        name: String,
        base: Retained<AnyObject>,
        variants: [Option<Retained<AnyObject>>; 4],
    }

    /// The faces of the fonts a job may print in, made by AppKit's font manager on the main
    /// thread, which [`super::build_job`] chooses between off it.
    pub(super) struct Faces(Vec<Face>);

    // SAFETY: NSFont objects are immutable and Retained's retain and release are atomic; once
    // made, the faces are only read, by one thread at a time.
    unsafe impl Send for Faces {}

    /// A job's text with its styles, an `NSMutableAttributedString` that no thread but its
    /// holder's touches.
    pub(super) struct Styled(Option<Retained<AnyObject>>);

    // SAFETY: the string is built on one thread and handed whole to another; neither keeps a
    // reference.
    unsafe impl Send for Styled {}

    impl Faces {
        /// Call on the main thread: `NSFontManager` is not thread-safe.
        pub(super) fn for_input(input: &PrintInput) -> Self {
            let mut names = vec![input.font_regular.as_str()];
            if input.font_plain_bold != input.font_regular {
                names.push(&input.font_plain_bold);
            }
            autoreleasepool(|_| {
                // SAFETY: on the main thread, as the method's contract says.
                Self(
                    names
                        .into_iter()
                        .filter_map(|name| unsafe { face(name, input.size, true) })
                        .collect(),
                )
            })
        }

        /// The test rig's faces, made without the font manager: every variant is the base font.
        #[cfg(test)]
        pub(super) fn plain(name: &str, size: f64) -> Self {
            // SAFETY: NSFont's constructors, on any thread.
            autoreleasepool(|_| Self(unsafe { face(name, size, false) }.into_iter().collect()))
        }

        /// `job`'s attributed string, off the main thread.
        pub(super) fn style(&self, job: &Job) -> Styled {
            let face = self.0.iter().find(|face| face.name == job.font);
            // SAFETY: the faces are live and only read; the string is new.
            Styled(autoreleasepool(|_| unsafe { styled_text(job, face) }))
        }
    }

    /// The font named `name` at `size`, the user's fixed-pitch font when there is none, and its
    /// variants through the font manager when `traits`, else the font itself.
    ///
    /// # Safety
    /// With `traits`, call on the main thread.
    unsafe fn face(name: &str, size: f64, traits: bool) -> Option<Face> {
        // SAFETY: AppKit calls with the argument types their selectors declare.
        unsafe {
            let named: Option<Retained<AnyObject>> = match ns_string(name) {
                Some(name) => msg_send![class!(NSFont), fontWithName: &*name, size: size],
                None => None,
            };
            let base: Option<Retained<AnyObject>> = match named {
                Some(font) => Some(font),
                None => msg_send![class!(NSFont), userFixedPitchFontOfSize: size],
            };
            let base = base?;
            let variants = if traits {
                let actual: Retained<AnyObject> = msg_send![&*base, fontName];
                let utf8: *const std::ffi::c_char = msg_send![&*actual, UTF8String];
                let actual = std::ffi::CStr::from_ptr(utf8).to_string_lossy();
                [0u8, 1, 2, 3].map(|bits| styled_font(&actual, size, bits & 1 != 0, bits & 2 != 0))
            } else {
                [0u8; 4].map(|_| Some(base.clone()))
            };
            Some(Face {
                name: name.to_owned(),
                base,
                variants,
            })
        }
    }

    /// `job.utf16` in black and `face`, then each paint's colours, face and underline over its
    /// range, clamped to the string's own length (FILE-PRINT-1). Without a face the text is
    /// only black.
    ///
    /// # Safety
    /// `face`'s objects are live and no other thread mutates them.
    unsafe fn styled_text(job: &Job, face: Option<&Face>) -> Option<Retained<AnyObject>> {
        // SAFETY: Foundation and AppKit calls with the argument types their selectors declare,
        // on objects this function made or `face` holds.
        unsafe {
            let text = ns_string_utf16(&job.utf16)?;
            let black: Option<Retained<AnyObject>> = msg_send![class!(NSColor), blackColor];
            let black = black?;
            let mut base = vec![(NSForegroundColorAttributeName, &*black)];
            if let Some(face) = face {
                base.push((NSFontAttributeName, &*face.base));
            }
            let base = dictionary(&base)?;
            let string: Allocated<AnyObject> = msg_send![class!(NSMutableAttributedString), alloc];
            let string: Option<Retained<AnyObject>> =
                msg_send![string, initWithString: &*text, attributes: &*base];
            let string = string?;
            let Some(face) = face else {
                return Some(string);
            };
            let len: usize = msg_send![&*string, length];
            let single: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithInteger: 1isize];
            let mut colours: HashMap<[u8; 3], Option<Retained<AnyObject>>> = HashMap::new();
            let mut attributes: HashMap<Paint, Option<Retained<AnyObject>>> = HashMap::new();
            let _: () = msg_send![&*string, beginEditing];
            for (range, paint) in &job.paints {
                let (start, end) = (range.start.min(len), range.end.min(len));
                if start >= end {
                    continue;
                }
                let made = attributes.entry(*paint).or_insert_with(|| {
                    let variant = usize::from(paint.bold) | usize::from(paint.italic) << 1;
                    let face = face.variants[variant].as_ref()?;
                    let mut colour_of =
                        |rgb: [u8; 3]| colours.entry(rgb).or_insert_with(|| colour(rgb)).clone();
                    let (fore, back) = (colour_of(paint.fore)?, colour_of(paint.back)?);
                    let mut pairs = vec![
                        (NSForegroundColorAttributeName, &*fore),
                        (NSBackgroundColorAttributeName, &*back),
                        (NSFontAttributeName, &**face),
                    ];
                    if paint.underline {
                        pairs.push((NSUnderlineStyleAttributeName, &*single));
                    }
                    dictionary(&pairs)
                });
                if let Some(made) = made {
                    let range = TextRange {
                        location: start,
                        length: end - start,
                    };
                    let _: () = msg_send![&*string, addAttributes: &**made, range: range];
                }
            }
            let _: () = msg_send![&*string, endEditing];
            Some(string)
        }
    }

    pub(super) fn print(window: Option<&Window>, job: Job, styled: Styled) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = window.map(HasWindowHandle::window_handle);
        let ns_view = match handle.and_then(Result::ok).map(|handle| handle.as_raw()) {
            Some(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => std::ptr::null_mut(),
        };
        autoreleasepool(|_| {
            // SAFETY: AppKit calls on the main thread with the argument types their selectors
            // declare; `ns_view` is GPUI's live view for `window`, or null. The print operation retains the
            // text view until it finishes.
            unsafe {
                let Some(styled) = styled.0 else {
                    return;
                };
                let text_len: usize = msg_send![&*styled, length];
                let Some(title) = ns_string(&job.title) else {
                    return;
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
                let settings = &job.settings;
                let part_font = |part: &npp_core::print::PartFont| {
                    styled_font(&part.name, part.size, part.bold, part.italic)
                };
                let (Some(header_font), Some(footer_font)) = (
                    part_font(&settings.header_font),
                    part_font(&settings.footer_font),
                ) else {
                    return;
                };
                // Printer.cpp:105-122, 170-174: the printer's unprintable margins, or the
                // user's where wider, and a band of one and a half footer lines in from each.
                let printable: Rect = msg_send![&*info, imageablePageBounds];
                let physical = [
                    printable.x,
                    paper.height - printable.y - printable.size.height,
                    paper.width - printable.x - printable.size.width,
                    printable.y,
                ]
                .map(|margin| margin.max(0.0));
                let band = line_height(&footer_font) * 1.5;
                let [left, top, right, bottom] = settings.text_margins(physical, band);
                let _: () = msg_send![&*info, setLeftMargin: left];
                let _: () = msg_send![&*info, setTopMargin: top];
                let _: () = msg_send![&*info, setRightMargin: right];
                let _: () = msg_send![&*info, setBottomMargin: bottom];
                let frame = Rect {
                    x: 0.0,
                    y: 0.0,
                    size: Size {
                        width: (paper.width - left - right).max(72.0),
                        height: 1.0,
                    },
                };
                let view: Allocated<AnyObject> = msg_send![print_view_class(), alloc];
                let view: Option<Retained<AnyObject>> = msg_send![view, initWithFrame: frame];
                let Some(view) = view else {
                    return;
                };
                let associate = |key: &u8, object: *mut AnyObject| {
                    objc2::ffi::objc_setAssociatedObject(
                        Retained::as_ptr(&view).cast_mut(),
                        (key as *const u8).cast(),
                        object,
                        objc2::ffi::OBJC_ASSOCIATION_RETAIN,
                    );
                };
                let parts: Vec<Retained<AnyObject>> = job
                    .header
                    .iter()
                    .chain(&job.footer)
                    .filter_map(|part| ns_string(part))
                    .collect();
                if parts.len() == 6 {
                    let pointers: Vec<*mut AnyObject> = parts
                        .iter()
                        .map(|part| Retained::as_ptr(part).cast_mut())
                        .collect();
                    let array: *mut AnyObject = msg_send![
                        class!(NSArray),
                        arrayWithObjects: pointers.as_ptr(),
                        count: pointers.len()
                    ];
                    associate(&PARTS, array);
                }
                let fonts = [
                    Retained::as_ptr(&header_font).cast_mut(),
                    Retained::as_ptr(&footer_font).cast_mut(),
                ];
                let fonts: *mut AnyObject =
                    msg_send![class!(NSArray), arrayWithObjects: fonts.as_ptr(), count: 2usize];
                associate(&FONTS, fonts);
                let clamped_breaks: Vec<usize> = job
                    .breaks
                    .iter()
                    .map(|&offset| offset.min(text_len))
                    .collect();
                let breaks: *mut AnyObject = msg_send![
                    class!(NSData),
                    dataWithBytes: clamped_breaks.as_ptr().cast::<c_void>(),
                    length: std::mem::size_of_val(clamped_breaks.as_slice())
                ];
                associate(&BREAKS, breaks);
                // The text and its styles, built off the main thread.
                let storage: *mut AnyObject = msg_send![&*view, textStorage];
                if let Some(storage) = storage.as_ref() {
                    let _: () = msg_send![storage, setAttributedString: &*styled];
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

    /// The styled string's length, its first unit, and the job's paint ranges past that length.
    #[cfg(test)]
    pub(super) fn inspect(styled: &Styled, job: &Job) -> (usize, Option<u16>, usize) {
        let Some(string) = &styled.0 else {
            return (0, None, job.paints.len());
        };
        // SAFETY: Foundation calls on a live attributed string.
        unsafe {
            let len: usize = msg_send![&**string, length];
            let text: Retained<AnyObject> = msg_send![&**string, string];
            let first = (len > 0).then(|| {
                let unit: u16 = msg_send![&*text, characterAtIndex: 0usize];
                unit
            });
            let past = job
                .paints
                .iter()
                .filter(|(range, _)| range.end > len)
                .count();
            (len, first, past)
        }
    }

    /// Whether the styled string's unit at `index` carries a paint's background.
    #[cfg(test)]
    pub(super) fn painted_at(styled: &Styled, index: usize) -> bool {
        let Some(string) = &styled.0 else {
            return false;
        };
        // SAFETY: Foundation calls on a live attributed string, `index` within its length.
        unsafe {
            let value: Option<Retained<AnyObject>> = msg_send![
                &**string,
                attribute: NSBackgroundColorAttributeName,
                atIndex: index,
                effectiveRange: std::ptr::null_mut::<TextRange>()
            ];
            value.is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::VisualTestContext;

    use super::*;
    use crate::commands::edit::tests::{editor_window, send, set_marked};
    use npp_core::formats::langs::LangType;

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

    /// FILE-PRINT-1: `lineNumber`, `formFeedPageBreak`, `printOption`, the header and footer
    /// fonts and the margins come from config.xml (`Parameters.cpp:6714-6743`; `Printer.cpp:105-174`,
    /// 325-333, 410-435).
    #[gpui::test]
    async fn print_options_come_from_config_xml(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇint a;\n\u{c}é = 1;", cx);
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        assert_eq!(
            job.text, "1  int a;\n2  \u{240c}é = 1;",
            "defaults: numbers, no break"
        );
        assert!(job.breaks.is_empty());
        // The default `printOption` 3: colour on white.
        assert!(job.paints.iter().all(|(_, paint)| paint.back == [0xff; 3]));
        assert_eq!(job.settings, npp_core::print::Settings::default());
        cx.update(|_, cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            for (attr, raw) in [
                ("lineNumber", "no"),
                ("formFeedPageBreak", "yes"),
                ("printOption", "2"),
                ("headerFontName", "Menlo"),
                ("headerFontStyle", "1"),
                ("headerFontSize", "12"),
                ("footerFontSize", "7"),
                ("margeLeft", "20"),
                ("margeTop", "15"),
            ] {
                preferences.change("Print", Some(attr), raw);
            }
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        assert_eq!(job.text, "int a;\né = 1;");
        // The page after the form feed starts at "é", UTF-16 offset 7.
        assert_eq!(job.breaks, [7]);
        assert_eq!(job.paints.last().map(|(range, _)| range.end), Some(13));
        assert!(
            job.paints
                .iter()
                .all(|(_, paint)| (paint.fore, paint.back) == ([0; 3], [0xff; 3])),
            "black on white"
        );
        let settings = &job.settings;
        assert_eq!(
            (
                settings.header_font.name.as_str(),
                settings.header_font.size
            ),
            ("Menlo", 12.0)
        );
        assert!(settings.header_font.bold && !settings.header_font.italic);
        assert_eq!(settings.footer_font.size, 7.0);
        assert_eq!(settings.margins, [20, 15, 0, 0]);
    }

    /// A form feed printed as `␌` is three bytes for the document's one: the styles after it
    /// still land on their own characters (security review of 55f1b06: they landed two bytes
    /// early, inside a character, and the job panicked).
    #[gpui::test]
    async fn styles_after_a_form_feed_symbol_keep_their_place(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇ\u{c}return éé;", cx);
        cx.update(|_, cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one");
            crate::highlight::set_language(&buffer, LangType::Cpp, "", cx);
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        assert_eq!(job.text, "1  \u{240c}return éé;");
        // INSTRUCTION WORD is bold blue (stylers.xml).
        let bold: Vec<Range<usize>> = job
            .paints
            .iter()
            .filter(|(_, paint)| paint.bold && paint.fore == [0, 0, 0xff])
            .map(|(range, _)| range.clone())
            .collect();
        // "return" is UTF-16 units 4..10, after "1  " and the symbol.
        assert_eq!(bold, vec![4..10], "{:?}", job.paints);
    }

    /// `printOption` 0 prints the screen's colours: a C++ keyword in its style (INSTRUCTION WORD, bold blue), the rest in the
    /// Default Style (`EditView.cxx:2736-2749`).
    #[gpui::test]
    async fn printed_colours_are_the_documents_styles(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇreturn a;", cx);
        cx.update(|_, cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one");
            crate::highlight::set_language(&buffer, LangType::Cpp, "", cx);
            cx.global_mut::<crate::preferences::Preferences>().change(
                "Print",
                Some("printOption"),
                "0",
            );
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        let at = |offset: usize| {
            job.paints
                .iter()
                .find(|(range, _)| range.contains(&offset))
                .map(|(_, paint)| *paint)
                .expect("painted")
        };
        // "1  return a;": the number, then the keyword, then the identifier.
        let (number, keyword, plain) = (at(0), at(3), at(10));
        assert_ne!(keyword.fore, plain.fore, "the keyword has its own colour");
        assert_eq!(number.back, [0xff; 3], "the line numbers print on white");
        assert!(keyword.bold, "stylers.xml's INSTRUCTION WORD is bold");
    }

    /// FILE-PRINT-2: the header and footer are config.xml's `Print` parts, the date variables
    /// and the Run variables expanded and the page number left for each page
    /// (`Printer.cpp:260-320`, 352-356); empty parts print nothing.
    #[gpui::test]
    async fn the_header_and_footer_come_from_config_xml(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇx", cx);
        cx.update(|_, cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change(
                "Print",
                Some("headerLeft"),
                "$(FILE_NAME) p. $(CURRENT_PRINTING_PAGE)",
            );
            preferences.change("Print", Some("footerRight"), "$(SHORT_DATE)|$(TIME)");
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        assert_eq!(job.header[0], "new 1 p. $(CURRENT_PRINTING_PAGE)");
        assert_eq!(job.header[1..], ["", ""]);
        assert_eq!(job.footer[..2], ["", ""]);
        let (date, time) = job.footer[2].split_once('|').expect("both");
        assert!(!date.is_empty() && !date.contains("$("), "{date}");
        assert!(!time.is_empty() && !time.contains("$("), "{time}");
    }

    /// A leading U+FEFF prints as in the editor, and every range print styles is within the
    /// string it styles, so AppKit raises no range exception; adjacent runs that print alike
    /// reach AppKit as one.
    #[gpui::test]
    async fn leading_bom_styles_without_range_exception_and_merges_adjacent_paints(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇ\u{FEFF}return a;", cx);
        cx.update(|_, cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one");
            crate::highlight::set_language(&buffer, LangType::Cpp, "", cx);
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("Print", Some("lineNumber"), "no");
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        let styled = appkit::Faces::plain(&job.font, job.size).style(&job);
        let (len, first, past) = appkit::inspect(&styled, &job);
        assert_eq!(first, Some(0xFEFF), "the string keeps the leading U+FEFF");
        assert_eq!(
            len,
            job.utf16.len(),
            "the paints count on the string they style"
        );
        assert_eq!(past, 0, "every paint range is within the string");
        assert_eq!(
            job.paints.last().map(|(range, _)| range.end),
            Some(len),
            "the last paint ends at the string's end"
        );

        // A paint past the string's end styles it through its last unit, and no further.
        let mut overlong = job.clone();
        let paint = overlong.paints.first().expect("a paint").1;
        overlong.paints = vec![(len - 3..len + 100, paint)];
        let styled = appkit::Faces::plain(&overlong.font, overlong.size).style(&overlong);
        assert_eq!(appkit::inspect(&styled, &overlong).0, len);
        assert!(!appkit::painted_at(&styled, len - 4));
        assert!((len - 3..len).all(|at| appkit::painted_at(&styled, at)));

        // NUMBER and Default Style, both black on white and regular under `printOption` 2.
        set_marked(&editor, "ˇ1 2 3", cx);
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "Print",
                Some("printOption"),
                "2",
            );
        });
        send("IDM_FILE_PRINTNOW", &workspace, cx);
        let job = PRINTED.with(|printed| printed.take()).pop().expect("a job");
        assert_eq!(
            job.paints.len(),
            1,
            "adjacent runs with identical black-on-white attributes merge into 1: {:?}",
            job.paints
        );
    }
}
