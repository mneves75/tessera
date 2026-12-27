use std::ffi::{CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSLayoutAttribute, NSModalResponseOK, NSOpenPanel, NSPopUpButton, NSSavePanel, NSStackView,
    NSTextField, NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{NSArray, NSRect, NSString, NSURL};

pub(super) struct Choices<'a> {
    pub(super) label: &'a str,
    pub(super) values: &'a [String],
    pub(super) selected: usize,
}

fn popup(
    spec: Choices<'_>,
    mtm: MainThreadMarker,
) -> (Retained<NSStackView>, Retained<NSPopUpButton>) {
    let label = NSTextField::labelWithString(&NSString::from_str(spec.label), mtm);
    let button = NSPopUpButton::initWithFrame_pullsDown(mtm.alloc(), NSRect::ZERO, false);
    for value in spec.values {
        button.addItemWithTitle(&NSString::from_str(value));
    }
    let selected = isize::try_from(spec.selected).expect("an AppKit menu index");
    button.selectItemAtIndex(selected);
    button.setEnabled(spec.values.len() > 1);
    let views = NSArray::<NSView>::from_slice(&[&label, &button]);
    let row = NSStackView::stackViewWithViews(&views, mtm);
    row.setSpacing(8.0);
    (row, button)
}

fn file_path(url: &NSURL) -> PathBuf {
    // SAFETY: AppKit gives a file URL. Copy its NUL-terminated path while the URL is alive.
    let path = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) };
    OsStr::from_bytes(path.to_bytes()).into()
}

fn configure(panel: &NSSavePanel, folder: &Path) {
    panel.setCanCreateDirectories(true);
    if let Ok(path) = CString::new(folder.as_os_str().as_bytes()) {
        // SAFETY: The directory is expressed as a NUL-terminated filesystem path.
        let url = unsafe {
            NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
                std::ptr::NonNull::from(path.as_bytes_with_nul()).cast(),
                true,
                None,
            )
        };
        panel.setDirectoryURL(Some(&url));
    }
}

pub(super) fn open(
    options: &gpui::PathPromptOptions,
    folder: &Path,
    encoding: Option<Choices<'_>>,
) -> Option<(Vec<PathBuf>, usize)> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    configure(&panel, folder);
    panel.setCanChooseFiles(options.files);
    panel.setCanChooseDirectories(options.directories);
    panel.setAllowsMultipleSelection(options.multiple);
    panel.setResolvesAliases(false);
    let prompt = options.prompt.as_deref().map(NSString::from_str);
    panel.setPrompt(prompt.as_deref());
    panel.setAccessoryView(None);
    let button = encoding.map(|spec| {
        let (row, button) = popup(spec, mtm);
        row.setFrameSize(row.fittingSize());
        panel.setAccessoryView(Some(&row));
        panel.setAccessoryViewDisclosed(true);
        button
    });
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let paths = panel
        .URLs()
        .to_vec()
        .iter()
        .map(|url| file_path(url))
        .collect();
    let selected = button.map_or(0, |button| button.indexOfSelectedItem());
    Some((paths, usize::try_from(selected).ok()?))
}

pub(super) fn save(
    folder: &Path,
    suggested: Option<&str>,
    encoding: Choices<'_>,
    line_endings: Choices<'_>,
) -> Option<(PathBuf, usize, usize)> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSSavePanel::savePanel(mtm);
    configure(&panel, folder);
    if let Some(suggested) = suggested {
        panel.setNameFieldStringValue(&NSString::from_str(suggested));
    }
    let (encoding_row, encoding) = popup(encoding, mtm);
    let (eol_row, eol) = popup(line_endings, mtm);
    let rows = NSArray::<NSView>::from_slice(&[&encoding_row, &eol_row]);
    let view = NSStackView::stackViewWithViews(&rows, mtm);
    view.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    view.setAlignment(NSLayoutAttribute::Leading);
    view.setSpacing(6.0);
    view.setFrameSize(view.fittingSize());
    panel.setAccessoryView(Some(&view));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let url = panel.URL()?;
    Some((
        file_path(&url),
        usize::try_from(encoding.indexOfSelectedItem()).ok()?,
        usize::try_from(eol.indexOfSelectedItem()).ok()?,
    ))
}
