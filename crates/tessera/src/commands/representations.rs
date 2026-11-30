//! View › Show Symbol › Show Non-Printing Characters, Show Control Characters & Unicode EOL and
//! Show Wrap Symbol (06-commands, VIEW-NPC-1 and VIEW-WRAPSYM-1): characters drawn as Scintilla
//! draws them under Notepad++'s representations (`npp_core::symbols::drawn`), through the
//! vendored `editor`'s representations hook, and Scintilla's wrap marker at the end of each
//! wrapped row, through its `WrapIndicator` hook.

use std::rc::Rc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use editor::Editor;
use editor::display_map::Representation;
use gpui::{App, Bounds, Context, Entity, Pixels, TextAlign, TextRun, Window, point, px};
use npp_core::symbols::{
    Characters, Drawn, EolLook, NpcMode, always_shown, custom_coloured, drawn,
    in_emoji_tag_sequence,
};
use theme::ActiveTheme as _;
use workspace::{MultiWorkspace, Workspace};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them). They change view state, so plugins may not run
/// them (`plugins::PLUGIN_COMMANDS`).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_VIEW_NPC",
    "IDM_VIEW_NPC_CCUNIEOL",
    "IDM_VIEW_WRAP_SYMBOL",
];

pub(crate) const REACHES_OUT: &[&str] = &[];

/// The character fields and the wrap visual flag, at Notepad++'s defaults
/// (`Parameters.h:931-936`; `SC_WRAPVISUALFLAG_NONE`) until [`apply`] reads `config.xml`'s
/// `npcShow`, `ccShow`, `npcMode`, `npcIncludeCcUniEOL`, `npcCustomColor` and
/// `wrapSymbolShow`. The editor's hooks have no app context, so the state is the process's.
static CHARACTERS: RwLock<Characters> = RwLock::new(Characters::DEFAULT);
static WRAP_SYMBOL: AtomicBool = AtomicBool::new(false);
/// *Non-printing characters custom color*'s `fgColor`, `liteGrey` where the styles set none
/// (`setNpcAndCcUniEOL`, `ScintillaEditView.cpp:1707-1722`).
static NPC_COLOUR: RwLock<[u8; 3]> = RwLock::new(LITE_GREY);

/// `liteGrey` (`Common.h`).
const LITE_GREY: [u8; 3] = [0xC0, 0xC0, 0xC0];

fn characters() -> Characters {
    *CHARACTERS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The character fields and `wrapSymbolShow` this app last applied.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Applied(Characters, bool);

impl Default for Applied {
    fn default() -> Self {
        Applied(Characters::DEFAULT, false)
    }
}

impl gpui::Global for Applied {}

/// Installs the hooks.
pub(crate) fn init(cx: &mut App) {
    editor::display_map::set_representations(represent);
    editor::display_map::set_representation_colours(colour);
    editor::display_map::set_drawn_alone(drawn_alone);
    cx.set_global(editor::WrapIndicator(Rc::new(paint_wrap_symbol)));
}

/// A bidi control or tag character is always its label (CFG-DEV-9); otherwise Notepad++'s label
/// or nothing, and where Tessera draws neither, Zed's own choice, which keeps an invisible
/// character visible.
fn represent(c: char) -> Option<Representation> {
    if let Some(label) = always_shown(c) {
        return Some(Representation::Text(label));
    }
    match drawn(c, &characters()) {
        Drawn::Glyph => None,
        Drawn::Hidden => Some(Representation::Hidden),
        Drawn::Label(label) => Some(Representation::Text(label)),
    }
}

/// `npcCustomColor`'s colour for the representations it covers (VIEW-NPC-3).
fn colour(c: char) -> Option<gpui::Hsla> {
    if !custom_coloured(c, &characters()) {
        return None;
    }
    let [r, g, b] = *NPC_COLOUR
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(gpui::rgb(u32::from_be_bytes([0, r, g, b])).into())
}

/// A character Tessera represents is drawn as its own even inside a grapheme, as Scintilla draws
/// each one, except a tag of an RGI emoji tag sequence, which draws as the emoji (CFG-DEV-9).
fn drawn_alone(text: &str, offset: usize) -> bool {
    text[offset..]
        .chars()
        .next()
        .is_some_and(|c| represent(c).is_some() && !in_emoji_tag_sequence(text, offset))
}

/// Show Non-Printing Characters' check.
pub(crate) fn npc_shown() -> bool {
    characters().npc
}

/// Show Control Characters & Unicode EOL's check.
pub(crate) fn cc_uni_eol_shown() -> bool {
    characters().cc_uni_eol
}

/// Show Wrap Symbol's check.
pub(crate) fn wrap_symbol_shown() -> bool {
    WRAP_SYMBOL.load(Ordering::Relaxed)
}

/// Sets both character checks (Show All Characters, `NppCommands.cpp:2666-2685`), kept in
/// `config.xml`'s `npcShow` and `ccShow` (written at `Parameters.cpp:7603`, `:7608`).
pub(crate) fn show_characters(npc: bool, cc_uni_eol: bool, cx: &mut App) {
    crate::preferences::set_view_field("npcShow", if npc { "show" } else { "hide" }, cx);
    crate::preferences::set_view_field("ccShow", if cc_uni_eol { "yes" } else { "no" }, cx);
}

/// Takes `npcShow`, `ccShow`, `npcMode`, `npcIncludeCcUniEOL`, `npcCustomColor`,
/// `wrapSymbolShow` and `eolMode` (`Parameters.cpp:7288`, `:7313-7333`) and redraws, wrapping
/// every document again when a representation changed (VIEW-NPC-2).
pub(crate) fn apply(cx: &mut App) {
    let field = |attr| crate::preferences::view_field(attr, cx);
    let wanted = Characters {
        npc: field("npcShow") == "show",
        cc_uni_eol: field("ccShow") == "yes",
        mode: NpcMode::from_attribute(Some(&field("npcMode"))),
        include_cc_uni_eol: field("npcIncludeCcUniEOL") == "yes",
        custom_colour: field("npcCustomColor") == "yes",
    };
    let wrap = field("wrapSymbolShow") == "show";
    let eol = EolLook::from_attribute(Some(&field("eolMode")));
    colours(eol, cx);
    // Only a change of this app's file moves the process's state, which starts at the
    // defaults: a test app starting at the defaults leaves another test's state alone.
    let applied = Applied(wanted, wrap);
    if *cx.default_global::<Applied>() == applied {
        return;
    }
    cx.set_global(applied);
    let current = characters();
    // A colour alone keeps every width.
    let changed = Characters {
        custom_colour: wanted.custom_colour,
        ..current
    } != wanted;
    *CHARACTERS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = wanted;
    WRAP_SYMBOL.store(wrap, Ordering::Relaxed);
    if changed {
        // Deferred: a command runs inside its window's update, which hides that window's root.
        cx.defer(rewrap);
    }
    cx.refresh_windows();
}

/// The custom colours from the painted styles (`setCRLF`, `setNpcAndCcUniEOL`,
/// `ScintillaEditView.cpp:1656-1745`), and the line-end mark's look from `eol`; again whenever
/// the styles change ([`restyle`]).
fn colours(eol: EolLook, cx: &mut App) {
    let fg = |name: &str, cx: &App| {
        crate::highlight::widget(name, cx)
            .and_then(|style| style.fg.rgb())
            .unwrap_or(LITE_GREY)
    };
    *NPC_COLOUR
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
        fg("Non-printing characters custom color", cx);
    let [r, g, b] = fg("EOL custom color", cx);
    cx.set_global(editor::display_map::EolMarkLook {
        blob: eol.blob,
        colour: eol
            .custom_colour
            .then(|| gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()),
    });
}

/// After the styles change: the custom colours again.
pub(crate) fn restyle(cx: &mut App) {
    let eol = EolLook::from_attribute(Some(&crate::preferences::view_field("eolMode", cx)));
    colours(eol, cx);
}

/// A changed representation changes a line's width: Notepad++ sets the new representations and
/// redraws the view (`showNpc`, `showCcUniEol`, `ScintillaEditView.cpp:3395-3473`), and Scintilla
/// wraps each line by the width it draws. Zed's wrap map keeps its rows until an edit or a new wrap width, so
/// each document's wrap width is cleared: the editor element sets it again at its next layout,
/// which wraps every line with the new widths, as a window resize does.
fn rewrap(cx: &mut App) {
    let editors: Vec<Entity<Editor>> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspace().read(cx).items_of_type::<Editor>(cx))
        .collect();
    for editor in editors {
        editor.update(cx, |editor, cx| {
            editor
                .display_map
                .update(cx, |map, cx| map.set_wrap_width(None, cx));
            cx.notify();
        });
    }
}

/// `ScintillaEditView::showWrapSymbol` (`ScintillaEditView.h:500-503`): `SC_WRAPVISUALFLAG_END`
/// at `SC_WRAPVISUALFLAGLOC_DEFAULT`, Scintilla's bent arrow near the right border of each row
/// that wraps, in the theme's invisibles colour.
fn paint_wrap_symbol(row: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if !wrap_symbol_shown() {
        return;
    }
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let text = "\u{21B5}";
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: cx.theme().colors().editor_invisible,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.into(), font_size, &[run], None);
    let origin = point(row.right() - line.width - px(2.), row.top());
    line.paint(origin, row.size.height, TextAlign::Left, None, window, cx)
        .ok();
}

/// `NppCommands.cpp:2606-2625`, `:2628-2663`, `:2747-2752`: each item's check flips, every view
/// redraws, and All Characters' check follows (`allChecked`).
pub(crate) fn run(
    name: &str,
    _: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        "IDM_VIEW_NPC" => show_characters(!npc_shown(), cc_uni_eol_shown(), cx),
        "IDM_VIEW_NPC_CCUNIEOL" => show_characters(npc_shown(), !cc_uni_eol_shown(), cx),
        // Kept in `wrapSymbolShow` (written at `Parameters.cpp:7585`).
        "IDM_VIEW_WRAP_SYMBOL" => crate::preferences::set_view_field(
            "wrapSymbolShow",
            if wrap_symbol_shown() { "hide" } else { "show" },
            cx,
        ),
        _ => {}
    }
    crate::menus::refresh(cx);
    super::done()
}

/// Tests that change these process-wide checks hold this lock, and start from the defaults.
#[cfg(test)]
pub(crate) fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *CHARACTERS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Characters::DEFAULT;
    WRAP_SYMBOL.store(false, Ordering::Relaxed);
    guard
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use editor::display_map::ChunkReplacement;
    use editor::display_map::DisplayRow;
    use gpui::{TestAppContext, VisualTestContext, WindowHandle};
    use language::LanguageAwareStyling;

    use super::*;

    /// A style's `fgColor` in the painted styles.
    fn style_fg(name: &str, cx: &mut TestAppContext) -> gpui::Hsla {
        let [r, g, b] = cx
            .read(|cx| crate::highlight::widget(name, cx))
            .and_then(|style| style.fg.rgb())
            .expect("the shipped styles set it");
        gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
    }

    fn perform(name: &str, window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::commands::run(name, workspace, window, cx)
                        .expect("performed")
                        .detach();
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn editor(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> Entity<Editor> {
        window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).active_item_as::<Editor>(cx)
            })
            .expect("window")
            .expect("an editor")
    }

    /// The text each replaced character is drawn as, in order, as the editor paints its rows.
    fn replaced(
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        cx: &mut TestAppContext,
    ) -> Vec<String> {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let style = editor.style(cx).clone();
                    let snapshot = editor.snapshot(window, cx);
                    let rows = DisplayRow(0)..DisplayRow(snapshot.max_point().row().0 + 1);
                    let styling = LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    };
                    snapshot
                        .highlighted_chunks(rows, styling, &style)
                        .filter_map(|chunk| match chunk.replacement {
                            Some(ChunkReplacement::Str(text)) => Some(text.to_string()),
                            _ => None,
                        })
                        .collect()
                })
            })
            .expect("window")
    }

    /// A control, a no-break space, a Unicode line end, a right-to-left override and a tag
    /// character (one Zed keeps inside the text for emoji tag sequences).
    const TEXT: &str = "a\u{1}b\u{a0}c\u{2028}d\u{202e}e\u{e0061}f";

    /// VIEW-NPC-1 (ScintillaEditView.cpp:3395-3473, Parameters.h:931-936): at Notepad++'s
    /// defaults a control character and a Unicode line end show their names; a no-break space
    /// keeps Zed's placeholder; a bidi control and a tag character are always drawn visibly
    /// (CFG-DEV-9, against Trojan Source); Show Non-Printing Characters names the no-break space;
    /// Control Characters & Unicode EOL off hides the controls; the menu checks follow, and All
    /// Characters turns both on. The commands are view state: performed by
    /// `tessera-cli run`, never by a plugin.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn non_printing_characters_are_drawn_as_notepad_plus_plus_draws_them(
        cx: &mut TestAppContext,
    ) {
        let _lock = exclusive();
        let (_folder, _path, window, _) =
            crate::tests::one_document("npc.txt", TEXT.as_bytes(), cx).await;
        let editor = editor(window, cx);
        let checks = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.read(|cx| crate::menus::shown(cx).map(|state| state.symbols[2..].to_vec()))
        };
        assert_eq!(
            replaced(window, &editor, cx),
            ["SOH", "\u{2007}", "LS", "RLO", "TAG"]
        );
        perform("IDM_VIEW_NPC", window, cx);
        assert_eq!(
            replaced(window, &editor, cx),
            ["SOH", "NBSP", "LS", "RLO", "TAG"]
        );
        assert_eq!(checks(cx), Some(vec![false, true, true, false]));
        perform("IDM_VIEW_NPC_CCUNIEOL", window, cx);
        assert_eq!(
            replaced(window, &editor, cx),
            ["\u{200b}", "NBSP", "\u{200b}", "RLO", "TAG"]
        );
        assert_eq!(checks(cx), Some(vec![false, true, false, false]));
        perform("IDM_VIEW_ALL_CHARACTERS", window, cx);
        assert_eq!(
            replaced(window, &editor, cx),
            ["SOH", "NBSP", "LS", "RLO", "TAG"]
        );
        assert_eq!(checks(cx), Some(vec![true, true, true, false]));

        for name in STAYS_IN {
            assert_eq!(
                crate::commands::reach(name),
                Some(crate::menus::Reach::Editor),
                "{name}"
            );
            assert!(!crate::plugins::PLUGIN_COMMANDS.contains(name), "{name}");
        }
    }

    /// VIEW-NPC-3 (`showNpc`, `setNpcAndCcUniEOL`, `ScintillaEditView.cpp:1703-1745`,
    /// `:3395-3473`): `npcMode` 2 draws a non-printing character as its code point, and a
    /// control as one only with `npcIncludeCcUniEOL`; `npcCustomColor` gives the shown
    /// non-printing characters' boxes *Non-printing characters custom color*, and leaves the
    /// rest alone.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn the_npc_custom_colour_and_modes_reach_the_editor(cx: &mut TestAppContext) {
        let _lock = exclusive();
        let (_folder, _path, window, _) =
            crate::tests::one_document("npc.txt", TEXT.as_bytes(), cx).await;
        let editor = editor(window, cx);
        let set = |attr: &str, raw: &str, cx: &mut TestAppContext| {
            cx.update(|cx| crate::preferences::set_view_field(attr, raw, cx));
            cx.run_until_parked();
        };
        set("npcShow", "show", cx);
        set("npcMode", "2", cx);
        assert_eq!(
            replaced(window, &editor, cx),
            ["SOH", "U+00A0", "LS", "RLO", "TAG"]
        );
        set("npcIncludeCcUniEOL", "yes", cx);
        assert_eq!(
            replaced(window, &editor, cx),
            ["U+0001", "U+00A0", "U+2028", "RLO", "TAG"]
        );
        let backgrounds = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let style = editor.style(cx).clone();
                        let snapshot = editor.snapshot(window, cx);
                        let rows = DisplayRow(0)..DisplayRow(snapshot.max_point().row().0 + 1);
                        let styling = LanguageAwareStyling {
                            tree_sitter: false,
                            diagnostics: false,
                        };
                        snapshot
                            .highlighted_chunks(rows, styling, &style)
                            .filter(|chunk| {
                                matches!(chunk.replacement, Some(ChunkReplacement::Str(_)))
                            })
                            .map(|chunk| chunk.style.and_then(|style| style.background_color))
                            .collect::<Vec<_>>()
                    })
                })
                .expect("window")
        };
        let custom = style_fg("Non-printing characters custom color", cx);
        assert!(
            !backgrounds(cx).contains(&Some(custom)),
            "no custom colour yet"
        );
        set("npcCustomColor", "yes", cx);
        let painted = backgrounds(cx);
        assert_eq!(
            painted[..4],
            [Some(custom); 4],
            "RLO is a non-printing character"
        );
        assert_ne!(painted[4], Some(custom), "a tag character keeps its look");
        set("npcIncludeCcUniEOL", "no", cx);
        let painted = backgrounds(cx);
        assert_ne!(
            painted[0],
            Some(custom),
            "a control is coloured only when included"
        );
        assert_eq!(painted[1], Some(custom));
    }

    /// VIEW-EOL-2 (`setCRLF`, `ScintillaEditView.cpp:1656-1701`): `eolMode` sets the line-end
    /// mark's box and its *EOL custom color*; the default is a box in the theme's colours.
    #[gpui::test]
    async fn the_eol_mode_draws_the_mark_as_notepad_plus_plus_draws_it(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _) =
            crate::tests::one_document("eol.txt", b"a\r\nb\n", cx).await;
        let look = |cx: &mut TestAppContext| {
            cx.read(|cx| cx.try_global::<editor::display_map::EolMarkLook>().copied())
        };
        let grey = style_fg("EOL custom color", cx);
        let mut expected = editor::display_map::EolMarkLook {
            blob: true,
            colour: None,
        };
        assert_eq!(look(cx), Some(expected));
        for (raw, blob, colour) in [
            ("0", false, None),
            ("2", false, Some(grey)),
            ("3", true, Some(grey)),
            ("1", true, None),
        ] {
            cx.update(|cx| crate::preferences::set_view_field("eolMode", raw, cx));
            cx.run_until_parked();
            expected = editor::display_map::EolMarkLook { blob, colour };
            assert_eq!(look(cx), Some(expected), "eolMode {raw}");
        }
    }

    /// VIEW-WRAPSYM-1 (NppCommands.cpp:2747-2752, ScintillaEditView.h:500-503): with word wrap
    /// on, the editor asks for the wrap symbol at the end of each row that continues on the next,
    /// across the text area, and not at a line's last row; Show Wrap Symbol's check flips.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn the_wrap_symbol_is_drawn_at_each_wrapped_row(cx: &mut TestAppContext) {
        let _lock = exclusive();
        // The window takes whatever first-window bounds an earlier test recorded in the shared
        // store, up to the full 1920 px screen: 2000 characters wrap several times at any of them.
        let long = "word ".repeat(400);
        let text = format!("{long}\nshort");
        let (_folder, _path, window, _) =
            crate::tests::one_document("wrap.txt", text.as_bytes(), cx).await;
        let editor = editor(window, cx);
        editor.update(cx, |editor, cx| {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        perform("IDM_VIEW_WRAP_SYMBOL", window, cx);
        assert!(wrap_symbol_shown());

        thread_local!(static SEEN: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(Vec::new()) });
        cx.update(|cx| {
            cx.set_global(editor::WrapIndicator(Rc::new(|row, window, cx| {
                SEEN.with(|seen| seen.borrow_mut().push(row));
                paint_wrap_symbol(row, window, cx);
            })))
        });
        let draw = |cx: &mut TestAppContext| {
            SEEN.with(|seen| seen.borrow_mut().clear());
            window
                .update(cx, |_, window, _| window.refresh())
                .expect("window");
            cx.run_until_parked();
            VisualTestContext::from_window(window.into(), cx)
                .update(|window, cx| window.draw(cx).clear(cx));
            SEEN.with(|seen| seen.borrow().clone())
        };
        draw(cx);
        let rows = draw(cx);
        let wrapped = window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor
                        .snapshot(window, cx)
                        .row_infos(DisplayRow(0))
                        .filter(|row| row.wrapped_buffer_row.is_some())
                        .count()
                })
            })
            .expect("window");
        assert!(wrapped > 1, "the long line wraps: {wrapped}");
        assert_eq!(rows.len(), wrapped, "{rows:?}");
        assert!(
            rows.windows(2)
                .all(|pair| pair[0].top() < pair[1].top() && pair[0].right() == pair[1].right())
        );

        perform("IDM_VIEW_WRAP_SYMBOL", window, cx);
        assert!(!wrap_symbol_shown());
    }

    /// VIEW-NPC-2 (NppCommands.cpp:2606-2663, ScintillaEditView.cpp:3395-3473): with word wrap
    /// on, turning Show Control Characters & Unicode EOL off narrows a line of control characters
    /// at once, so it wraps to fewer rows without an edit, and turning it back on wraps it again.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn a_show_symbol_change_rewraps_the_lines_at_once(cx: &mut TestAppContext) {
        let _lock = exclusive();
        let text = format!("{}\nshort", "\u{1}".repeat(200));
        let (_folder, _path, window, _) =
            crate::tests::one_document("controls.txt", text.as_bytes(), cx).await;
        let editor = editor(window, cx);
        editor.update(cx, |editor, cx| {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        let rows = |cx: &mut TestAppContext| {
            for _ in 0..2 {
                window
                    .update(cx, |_, window, _| window.refresh())
                    .expect("window");
                cx.run_until_parked();
                VisualTestContext::from_window(window.into(), cx)
                    .update(|window, cx| window.draw(cx).clear(cx));
            }
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.snapshot(window, cx).max_point().row().0 + 1
                    })
                })
                .expect("window")
        };
        let shown = rows(cx);
        assert!(shown > 3, "200 SOH labels wrap: {shown} rows");
        perform("IDM_VIEW_NPC_CCUNIEOL", window, cx);
        let hidden = rows(cx);
        assert!(
            hidden < shown,
            "hidden controls are narrower: {hidden} of {shown} rows"
        );
        perform("IDM_VIEW_NPC_CCUNIEOL", window, cx);
        assert_eq!(rows(cx), shown);
    }

    /// CFG-DEV-9 (VIEW-NPC-1): the England, Scotland and Wales flags, the RGI emoji tag
    /// sequences, draw as the emoji, their tags unlabelled; a tag after a letter, a well-formed
    /// sequence spelling `abcdef` and a sequence with no cancel tag stay labelled.
    #[expect(
        clippy::await_holding_lock,
        reason = "the lock serializes tests that share the process-wide checks; each runs on its own thread"
    )]
    #[gpui::test]
    async fn an_emoji_tag_sequence_draws_as_its_emoji(cx: &mut TestAppContext) {
        let _lock = exclusive();
        let flag = |spec: &str, cancel: bool| -> String {
            let tags = spec
                .chars()
                .map(|c| char::from_u32(0xE0000 + c as u32).expect("a tag"));
            std::iter::once('\u{1F3F4}')
                .chain(tags)
                .chain(cancel.then_some('\u{E007F}'))
                .collect()
        };
        let text = format!(
            "{} {} {} a\u{E0061} {} {}\n",
            flag("gbeng", true),
            flag("gbsct", true),
            flag("gbwls", true),
            flag("abcdef", true),
            flag("gb", false),
        );
        let (_folder, _path, window, _) =
            crate::tests::one_document("flags.txt", text.as_bytes(), cx).await;
        let editor = editor(window, cx);
        assert_eq!(replaced(window, &editor, cx), ["TAG"; 10]);
    }
}
