//! The window title (VIEW-TITLE-1, `Notepad_plus::setTitle`, `Notepad_plus.cpp:4360-4394`): `*`
//! for an unsaved active document, its file name with `titleBar short` and its full path
//! otherwise, then ` - Tessera`. Zed's vendored workspace asks the [`workspace::WindowTitle`]
//! hook each time it sets the title, and again when a document turns dirty or clean. The test
//! is `commands::tab_colours::tests::the_title_follows_title_bar_short`.

use gpui::App;
use workspace::Workspace;

pub(crate) fn init(cx: &mut App) {
    cx.set_global(workspace::WindowTitle(Box::new(title)));
}

/// The title of `workspace`'s window from its active item.
fn title(workspace: &Workspace, cx: &App) -> Option<String> {
    let item = workspace.active_item(cx)?;
    let short = cx
        .try_global::<crate::preferences::Preferences>()
        .is_some_and(|preferences| {
            preferences.config.value("titleBar", Some("short")) == Some("yes")
        });
    let name = item.tab_content_text(0, cx).to_string();
    let path = item
        .act_as::<editor::Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
        .and_then(|buffer| Some(buffer.read(cx).file()?.as_local()?.abs_path(cx)));
    let shown = match (&path, short) {
        (Some(path), false) => path.to_string_lossy().into_owned(),
        (Some(path), true) => path
            .file_name()
            .map_or(name, |name| name.to_string_lossy().into_owned()),
        (None, _) => name,
    };
    let add = crate::commands::launch_flags::flags(cx).and_then(|line| line.title_add.as_deref());
    Some(npp_core::doc::window_title(
        item.is_dirty(cx),
        &shown,
        add.unwrap_or_default(),
    ))
}
