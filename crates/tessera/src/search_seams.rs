//! Seam probes for M3 (docs/specs/m3-search/plan.md, ticket 1): the Zed behaviors the search
//! design reads but had not run. They stay as canaries for each Zed bump: a failing probe means a
//! seam moved and the plan's fallback for it applies.

use std::{any::TypeId, collections::HashMap, time::Duration};

use editor::{Editor, HighlightKey, MultiBufferOffset, actions::SelectNext};
use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, MenuItem, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowKind, WindowOptions, div, hsla,
};
use language::Buffer;
use util::ResultExt as _;
use workspace::{MoveItemToPaneInDirection, MultiWorkspace, Workspace, pane::ActivateItem};
use zed_actions::buffer_search::Deploy;

use crate::menus::{NppCommand, NppMissing};

/// The six mark layers the plan borrows `HighlightsTreeView(n)` for: Find's Mark (indicator 31)
/// and the five token styles (indicators 25 to 21).
const LAYERS: usize = 6;

fn layer_colour(layer: usize) -> Hsla {
    hsla(layer as f32 / LAYERS as f32, 1.0, 0.5, 1.0)
}

/// Plan, "Marks": six background layers under `HighlightKey::HighlightsTreeView(0..6)` paint on one
/// editor at once, each its own colour, and clearing one leaves the rest. They are per editor, so
/// the registry paints every editor of the buffer. Zed's own users of the key (`language_tools`,
/// `debugger_ui`) are not linked, so nothing else writes these layers.
#[gpui::test]
fn borrowed_keys_paint_six_layers(cx: &mut TestAppContext) {
    let lock = include_str!("../../../Cargo.lock");
    for crate_name in ["language_tools", "debugger_ui"] {
        assert!(
            !lock.contains(&format!("name = \"{crate_name}\"\n")),
            "{crate_name} is linked and may write HighlightsTreeView"
        );
    }
    crate::tests::real_app_state(cx);
    let text = "one two three four five six\n";
    let buffer = cx.new(|cx| Buffer::local(text, cx));
    let first = cx.add_window(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));
    let second = cx.add_window(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));
    let words: Vec<(usize, usize)> = text
        .trim_end()
        .split(' ')
        .scan(0, |start, word| {
            let range = (*start, *start + word.len());
            *start += word.len() + 1;
            Some(range)
        })
        .collect();
    assert_eq!(words.len(), LAYERS);

    let painted = |editor: gpui::WindowHandle<Editor>, cx: &mut TestAppContext| {
        editor
            .update(cx, |editor, window, cx| {
                editor
                    .all_text_background_highlights(window, cx)
                    .into_iter()
                    .map(|(range, colour)| (range.start.column()..range.end.column(), colour))
                    .collect::<Vec<_>>()
            })
            .expect("window")
    };
    first
        .update(cx, |editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            for (layer, &(start, end)) in words.iter().enumerate() {
                let range = snapshot.anchor_after(MultiBufferOffset(start))
                    ..snapshot.anchor_before(MultiBufferOffset(end));
                editor.highlight_background(
                    HighlightKey::HighlightsTreeView(layer),
                    &[range],
                    move |_, _| layer_colour(layer),
                    cx,
                );
            }
        })
        .expect("window");
    let expected: Vec<_> = words
        .iter()
        .enumerate()
        .map(|(layer, &(start, end))| (start as u32..end as u32, layer_colour(layer)))
        .collect();
    assert_eq!(painted(first, cx), expected, "six layers, each its own");
    assert!(
        painted(second, cx).is_empty(),
        "layers are per editor: the other editor of the buffer shows none"
    );

    first
        .update(cx, |editor, _, cx| {
            editor.clear_background_highlights(HighlightKey::HighlightsTreeView(2), cx)
        })
        .expect("window");
    let mut rest = expected.clone();
    rest.remove(2);
    assert_eq!(
        painted(first, cx),
        rest,
        "clearing one layer leaves the other five"
    );
}

/// Plan, "Coordinates": one `Buffer::edit` call with several ranges, breaks among them, is one
/// undo step, between transactions finalized on each side, so Replace All is one Undo and never
/// merges with typing just before it.
#[gpui::test]
fn edit_batch_is_one_undo(cx: &mut TestAppContext) {
    crate::tests::real_app_state(cx);
    let buffer = cx.new(|cx| Buffer::local("a,b\nc,d\ne", cx));
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(0..0, "typed ")], None, cx);
        buffer.finalize_last_transaction();
        let typed = buffer.text();
        assert_eq!(typed, "typed a,b\nc,d\ne");
        // Commas become semicolons and the first break goes: four ranges, one call.
        buffer.edit(
            [(7..8, ";"), (9..10, ""), (11..12, ";"), (14..14, "!")],
            None,
            cx,
        );
        buffer.finalize_last_transaction();
        let replaced = buffer.text();
        assert_eq!(replaced, "typed a;bc;d\n!e");
        assert!(buffer.undo(cx).is_some());
        assert_eq!(buffer.text(), typed, "one undo takes the whole batch back");
        assert!(buffer.redo(cx).is_some());
        assert_eq!(buffer.text(), replaced, "one redo brings it all again");
        assert!(buffer.undo(cx).is_some());
        assert!(buffer.undo(cx).is_some());
        assert_eq!(buffer.text(), "a,b\nc,d\ne", "the typing is its own step");
    });
}

/// The probe's Find window: its root forwards the menu bar's actions to the workspace window that
/// owns it. A focused field inside it would handle Edit's actions first, being deeper on the path.
struct FindProbe {
    owner: AnyWindowHandle,
    focus: FocusHandle,
    /// One action per type the menu bar sends with a single value, forwarded as that value.
    menu_actions: Vec<Box<dyn Action>>,
}

/// The menu bar's action types that carry several values. GPUI hands an action listener the
/// action only as `&dyn Any`, so a type-wide listener (`on_boxed_action`) sends the one value it
/// was built with; these are forwarded by their concrete type instead, value and all.
fn typed_forwards() -> [TypeId; 5] {
    [
        TypeId::of::<NppCommand>(),
        TypeId::of::<SelectNext>(),
        TypeId::of::<Deploy>(),
        TypeId::of::<ActivateItem>(),
        TypeId::of::<MoveItemToPaneInDirection>(),
    ]
}

/// Forwards every `A` the root sees, as the value it was sent with.
fn forward_typed<A: Action + Clone>(root: gpui::Div, owner: AnyWindowHandle) -> gpui::Div {
    root.on_action(move |action: &A, _, cx| forward(owner, action.boxed_clone(), cx))
}

fn forward(owner: AnyWindowHandle, action: Box<dyn Action>, cx: &mut App) {
    cx.defer(move |cx| {
        owner
            .update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .log_err();
    });
}

impl Render for FindProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner;
        let mut root = div().track_focus(&self.focus).size_full();
        root = forward_typed::<NppCommand>(root, owner);
        root = forward_typed::<SelectNext>(root, owner);
        root = forward_typed::<Deploy>(root, owner);
        root = forward_typed::<ActivateItem>(root, owner);
        root = forward_typed::<MoveItemToPaneInDirection>(root, owner);
        for action in &self.menu_actions {
            root = root.on_boxed_action(&**action, move |action, _, cx| {
                forward(owner, action.boxed_clone(), cx)
            });
        }
        root.child("Find")
    }
}

/// Every action of the menu bar with a single value, one per type. `NppMissing` is left out, so
/// its items stay disabled. Panics when a type carries two values and is not forwarded typed.
fn menu_actions_by_type() -> Vec<Box<dyn Action>> {
    fn walk(
        items: &[MenuItem],
        found: &mut HashMap<TypeId, Box<dyn Action>>,
        several: &mut Vec<&'static str>,
    ) {
        for item in items {
            match item {
                MenuItem::Action { action, .. } => {
                    let type_id = action.as_any().type_id();
                    if type_id == TypeId::of::<NppMissing>() || typed_forwards().contains(&type_id)
                    {
                        continue;
                    }
                    match found.get(&type_id) {
                        Some(seen) if !seen.partial_eq(&**action) => several.push(action.name()),
                        Some(_) => {}
                        None => {
                            found.insert(type_id, action.boxed_clone());
                        }
                    }
                }
                MenuItem::Submenu(menu) => walk(&menu.items, found, several),
                _ => {}
            }
        }
    }
    let mut found = HashMap::new();
    let mut several = Vec::new();
    for menu in crate::menus::app_menus() {
        walk(&menu.items, &mut found, &mut several);
    }
    several.sort_unstable();
    several.dedup();
    assert!(
        several.is_empty(),
        "carry several values in the menu bar, so forward them typed: {several:?}"
    );
    found.into_values().collect()
}

/// Plan, "Find UI": with Tessera's floating Find window active, the menu bar's actions (sent to
/// the active window, `app_menu.rs:351-357`, `app.rs:2942`) reach the workspace window that owns
/// it, a Tessera command with its data; a command Tessera does not perform stays without a handler,
/// so its item stays disabled.
#[gpui::test]
async fn menu_reaches_workspace_from_find_window(cx: &mut TestAppContext) {
    let app_state = crate::tests::real_app_state(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder
        .path()
        .canonicalize()
        .expect("canonical")
        .join("a.txt");
    std::fs::write(&path, "a\nb\n").expect("write");
    cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
        .await
        .expect("window");
    let workspace_window = cx
        .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
        .expect("a workspace window");
    let workspace: Entity<Workspace> = workspace_window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let editors = |cx: &mut TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .filter_map(|item| item.act_as::<Editor>(cx))
                .collect::<Vec<_>>()
        })
    };
    run_until(cx, |cx| editors(cx).len() == 1);
    let buffer = editors(cx)[0].read_with(cx, |editor, cx| {
        editor.buffer().read(cx).as_singleton().expect("one buffer")
    });
    assert!(!buffer.read_with(cx, |buffer, _| buffer.is_dirty()));

    let owner: AnyWindowHandle = workspace_window.into();
    let find = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                kind: WindowKind::Floating,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    FindProbe {
                        owner,
                        focus,
                        menu_actions: menu_actions_by_type(),
                    }
                })
            },
        )
        .expect("the Find window")
    });
    find.update(cx, |_, window, _| window.activate_window())
        .expect("window");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(find.into()),
        "the Find window is the one the menu bar sends to"
    );

    let commands = npp_core::menu::commands();
    let id = |name: &str| {
        commands
            .iter()
            .find(|(_, _, id)| id.name == name)
            .unwrap_or_else(|| panic!("{name} is a command"))
            .2
    };
    let missing = commands
        .iter()
        .find(|(_, _, id)| crate::menus::coverage(*id) == crate::menus::Coverage::Missing)
        .expect("a missing command")
        .2;
    let to_windows = NppCommand {
        id: id("IDM_FORMAT_TODOS"),
    };
    find.update(cx, |_, window, cx| {
        assert!(window.is_action_available(&workspace::NewFile, cx));
        assert!(window.is_action_available(&to_windows, cx));
        assert!(
            !window.is_action_available(&NppMissing { id: missing }, cx),
            "a missing command stays disabled from the Find window"
        );
    })
    .expect("window");

    // File > New, a Zed action without data, opens a tab in the owner.
    cx.update(|cx| cx.dispatch_action(&workspace::NewFile));
    run_until(cx, |cx| editors(cx).len() == 2);
    // Edit > EOL Conversion > Windows, Tessera's command with its id, converts the owner's active
    // document, which the new tab now is: back to a.txt first.
    let first = editors(cx).remove(0);
    workspace_window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.activate_item(&first, true, true, window, cx)
            })
        })
        .expect("window");
    find.update(cx, |_, window, _| window.activate_window())
        .expect("window");
    cx.update(|cx| cx.dispatch_action(&to_windows));
    run_until(cx, |cx| buffer.read_with(cx, |buffer, _| buffer.is_dirty()));
}

/// Runs the app until `done` holds, letting real file system threads finish.
fn run_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("condition never held");
}
