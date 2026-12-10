//! File › Close, Close All and Close All but Pinned, and the tab's own closes, through Notepad++'s
//! question loop: every unsaved document of both views is asked about once, in Notepad++'s order,
//! before anything closes (ADR 0015 decision 1, VIEW-CLOSE-1). Yes saves as File › Save does (`documents::save_document`,
//! then `Pane::save_item`), and a document still dirty after it stops the close; No removes the
//! tab with no reload (`Pane::remove_item`).

use std::collections::{HashMap, HashSet};

use editor::Editor;
use gpui::{
    App, AsyncApp, AsyncWindowContext, Context, Entity, EntityId, PromptLevel, TaskExt as _, Window,
};
use language::Buffer;
use text::BufferSnapshot;
use workspace::{Pane, Workspace, item::ItemHandle};

/// Closing is counted with the editor: its only disk write is the user's own answer to the
/// unsaved-work question (ADR 0021).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_FILE_CLOSE",
    "IDM_FILE_CLOSEALL",
    "IDM_FILE_CLOSEALL_BUT_PINNED",
];

pub(crate) const REACHES_OUT: &[&str] = &[];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if name == "IDM_FILE_CLOSE" {
        return close_active(workspace, window, cx);
    }
    let project = workspace.project().clone();
    let plan = if name == "IDM_FILE_CLOSEALL" {
        close_all(workspace, cx)
    } else {
        // `fileCloseAllButPinned` (`NppIO.cpp:1512-1544`) through `fileCloseAllGiven`
        // (`:1383-1458`): each view's unpinned tabs right to left, main view first; Cancel stops
        // the questions and closes the ones answered so far.
        let order: Vec<_> = workspace
            .panes()
            .iter()
            .flat_map(|pane| tabs(pane, false, cx).into_iter().rev())
            .collect();
        Plan {
            asked: order,
            closes: Vec::new(),
            given: true,
        }
    };
    cx.spawn_in(window, async move |_, cx| close(plan, project, cx).await)
}

/// A view's tabs, the pinned ones left out unless `pinned`.
fn tabs(pane: &Entity<Pane>, pinned: bool, cx: &gpui::App) -> Vec<Tab> {
    let pane_read = pane.read(cx);
    let skip = if pinned { 0 } else { pane_read.pinned_count() };
    pane_read
        .items()
        .skip(skip)
        .map(|item| (pane.clone(), item.boxed_clone()))
        .collect()
}

/// `fileCloseAll` (`NppIO.cpp:1204-1400`): the main view's tabs, then the sub view's not already
/// asked about; Cancel or a failed save closes nothing. The closes run with the other view first,
/// each view right to left (`:1383-1399`).
fn close_all(workspace: &Workspace, cx: &gpui::App) -> Plan {
    let panes = workspace.panes();
    let active = workspace.active_pane();
    let mut order: Vec<_> = panes.iter().flat_map(|pane| tabs(pane, true, cx)).collect();
    let mut seen = std::collections::HashSet::new();
    order.retain(|(_, item)| seen.insert(document(item.as_ref(), cx)));
    let mut closes: Vec<_> = panes
        .iter()
        .filter(|pane| *pane != active)
        .chain(std::iter::once(active))
        .flat_map(|pane| tabs(pane, true, cx).into_iter().rev())
        .collect();
    closes.dedup_by_key(|(_, item)| item.item_id());
    Plan {
        asked: order,
        closes,
        given: false,
    }
}

/// Quit's `fileCloseAll(false, false)` (`NppBigSwitch.cpp:2964`, `NppIO.cpp:1204-1400`) over
/// every workspace of `windows`, a window close's over its own: every unsaved document is asked
/// about once, window by window, before anything closes, with Yes to all and No to all while more
/// than one is unsaved. Cancel, or a save refused or failed, stops it and closes nothing
/// (`:1264`, `:1277-1278`); otherwise every tab closes, with `_isAttemptingCloseOnQuit` set
/// ([`ClosingOnQuit`]). With `no_backup`, snapshot mode's quit when it trusts no payload, the
/// question is `NoBackupDoSaveFile`'s ([`Question::NoBackup`]). Resolves to whether every question
/// was answered.
pub(crate) async fn close_all_windows(
    windows: &[gpui::WindowHandle<workspace::MultiWorkspace>],
    no_backup: bool,
    cx: &mut AsyncApp,
) -> bool {
    close_windows_with_rescues(windows, no_backup, cx)
        .await
        .is_some()
}

/// As Close All, returning the rescued untitled documents for the session captured before close.
pub(crate) async fn close_windows_with_rescues(
    windows: &[gpui::WindowHandle<workspace::MultiWorkspace>],
    no_backup: bool,
    cx: &mut AsyncApp,
) -> Option<HashSet<EntityId>> {
    let mut plans = Vec::new();
    for window in windows {
        let found = window.read_with(cx, |multi, cx| {
            multi
                .workspaces()
                .map(|workspace| {
                    let workspace = workspace.read(cx);
                    (close_all(workspace, cx), workspace.project().clone())
                })
                .collect::<Vec<_>>()
        });
        // A window already gone has nothing to ask about.
        if let Ok(found) = found {
            plans.extend(
                found
                    .into_iter()
                    .map(|(plan, project)| (*window, plan, project)),
            );
        }
    }
    let mut asking = Asking {
        all: std::rc::Rc::new(
            plans
                .iter()
                .flat_map(|(_, plan, _)| plan.asked.iter().map(|(_, item)| item.boxed_clone()))
                .collect(),
        ),
        counted: None,
        question: if no_backup {
            Question::NoBackup
        } else {
            Question::DoSaveOrNot
        },
        prompt_all: PromptAll::AskEach,
        discarded: Vec::new(),
        approvals: HashMap::new(),
    };
    let mut closes = Vec::new();
    for (window, plan, project) in plans {
        let asked = plan.asked;
        let carried = asking.clone();
        let task = window.update(cx, |_, window, cx| {
            let project = project.clone();
            window.spawn(cx, async move |cx| {
                let mut asking = carried;
                let (_, finished) = ask_each(asked, &project, &mut asking, cx).await?;
                anyhow::Ok((asking, finished))
            })
        });
        match task {
            Ok(task) => match task.await {
                Ok((next, true)) => asking = next,
                Ok((_, false)) => return None,
                Err(error) => {
                    log::error!("the close questions: {error:#}");
                    return None;
                }
            },
            // The window closed meanwhile: its documents went with it.
            Err(_) => continue,
        }
        closes.push((window, project, plan.closes));
    }
    loop {
        let closing = tab_ids(closes.iter().flat_map(|(_, _, tabs)| tabs));
        let discarded = asking.discarded.clone();
        let approvals = asking.approvals.clone();
        let outcome = rescue_and_close(
            discarded,
            &closing,
            cx,
            |survivors_set, cx| {
                let mut stale = Vec::new();
                let mut seen = HashSet::new();
                for (index, (_, _, tabs)) in closes.iter().enumerate() {
                    for tab in stale_tabs(tabs, survivors_set, &approvals, cx) {
                        if seen.insert(document(tab.1.as_ref(), cx)) {
                            stale.push((index, tab));
                        }
                    }
                }
                stale
            },
            |cx| {
                with_closing_on_quit(cx, |cx| {
                    for (window, _, tabs) in &closes {
                        let tabs = tabs
                            .iter()
                            .map(|(pane, item)| (pane.clone(), item.boxed_clone()))
                            .collect();
                        window
                            .update(cx, |_, window, cx| remove(tabs, window, cx))
                            .ok();
                    }
                });
                true
            },
        )
        .await;
        match outcome {
            Ok(CloseOutcome::Closed(rescued)) => return Some(rescued),
            Ok(CloseOutcome::Stale(stale)) => {
                // Re-prompt explicitly for tabs that became dirty or changed after ask_each.
                asking.prompt_all = PromptAll::AskEach;
                cx.update(|cx| {
                    for (_, (_, item)) in &stale {
                        let id = document(item.as_ref(), cx);
                        asking.approvals.remove(&id);
                        asking.discarded.retain(|buf| buf.entity_id() != id);
                    }
                });
                for (index, tab) in stale {
                    let (window, project, _) = &closes[index];
                    let carried = asking.clone();
                    let project = project.clone();
                    let task = window.update(cx, |_, window, cx| {
                        window.spawn(cx, async move |cx| {
                            let mut asking = carried;
                            let (_, finished) =
                                ask_each(vec![tab], &project, &mut asking, cx).await?;
                            anyhow::Ok((asking, finished))
                        })
                    });
                    match task {
                        Ok(task) => match task.await {
                            Ok((next, true)) => asking = next,
                            Ok((_, false)) => return None,
                            Err(error) => {
                                log::error!("the close questions: {error:#}");
                                return None;
                            }
                        },
                        Err(_) => continue,
                    }
                }
            }
            Err(error) => {
                log::error!("could not rescue discarded documents: {error:#}");
                if let Some(answer) = windows.iter().find_map(|window| {
                    window
                        .update(cx, |_, window, cx| rescue_error(&error, window, cx))
                        .ok()
                }) {
                    let _ = answer.await;
                }
                return None;
            }
        }
    }
}

/// `_isAttemptingCloseOnQuit` (`Notepad_plus.h:380`), set while quit's or a window close's
/// [`close_all_windows`] closes the tabs: the last tab's close does not quit (`NppIO.cpp:960`),
/// and with `lock_recent` the closed files stay off the recent list
/// ([`crate::recent::locked_at_exit`]).
pub(crate) struct ClosingOnQuit {
    active: usize,
    pub(crate) lock_recent: bool,
}

impl gpui::Global for ClosingOnQuit {}

/// Whether [`close_all_windows`] is closing tabs now.
pub(crate) fn closing_on_quit(cx: &gpui::App) -> bool {
    cx.try_global::<ClosingOnQuit>()
        .is_some_and(|closing| closing.active > 0)
}

struct ClosingGuard<'a> {
    cx: &'a mut gpui::App,
    deferred: bool,
}

impl<'a> ClosingGuard<'a> {
    fn enter(cx: &'a mut gpui::App) -> Self {
        enter_closing_on_quit(cx);
        Self {
            cx,
            deferred: false,
        }
    }

    fn finish(mut self) {
        self.deferred = true;
        self.cx.defer(leave_closing_on_quit);
    }
}

impl Drop for ClosingGuard<'_> {
    fn drop(&mut self) {
        if !self.deferred {
            leave_closing_on_quit(self.cx);
        }
    }
}

fn with_closing_on_quit<R>(cx: &mut gpui::App, f: impl FnOnce(&mut gpui::App) -> R) -> R {
    let guard = ClosingGuard::enter(cx);
    let result = f(guard.cx);
    guard.finish();
    result
}

fn enter_closing_on_quit(cx: &mut gpui::App) {
    let lock_recent = crate::recent::locked_at_exit(cx);
    if cx.has_global::<ClosingOnQuit>() {
        let closing = cx.global_mut::<ClosingOnQuit>();
        closing.active += 1;
        closing.lock_recent |= lock_recent;
    } else {
        cx.set_global(ClosingOnQuit {
            active: 1,
            lock_recent,
        });
    }
}

fn leave_closing_on_quit(cx: &mut gpui::App) {
    if cx.has_global::<ClosingOnQuit>() {
        let done = {
            let closing = cx.global_mut::<ClosingOnQuit>();
            closing.active = closing.active.saturating_sub(1);
            closing.active == 0
        };
        if done {
            cx.remove_global::<ClosingOnQuit>();
        }
    }
}

/// File › Close (`IDM_FILE_CLOSE`, `NppCommands.cpp:394-397`): `fileClose` of the active tab;
/// done once it closed or its question stopped it.
pub(crate) fn close_active(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let pane = workspace.active_pane().clone();
    let Some(item) = pane.read(cx).active_item() else {
        return super::done();
    };
    let plan = one_tab(workspace, pane, item, cx);
    let project = workspace.project().clone();
    cx.spawn_in(window, async move |_, cx| close(plan, project, cx).await)
}

/// `TCN_TABDELETE` (`NppNotification.cpp:858-877`) from the tab's close button, a middle click,
/// or a double click with `doubleClick2Close` (`TabBar.cpp:1120-1132`, `:1204-1229`): `fileClose`
/// of that tab, which is shown first when it is unsaved.
pub(crate) fn close_tab(
    pane: Entity<Pane>,
    item: gpui::EntityId,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(workspace) = window
        .root::<workspace::MultiWorkspace>()
        .flatten()
        .map(|multi| multi.read(cx).workspace().clone())
    else {
        return;
    };
    let Some(item) = (pane.read(cx).items())
        .find(|tab| tab.item_id() == item)
        .map(|tab| tab.boxed_clone())
    else {
        return;
    };
    let workspace = workspace.read(cx);
    let plan = one_tab(workspace, pane, item, cx);
    let project = workspace.project().clone();
    window
        .spawn(cx, async move |cx| close(plan, project, cx).await)
        .detach_and_log_err(cx);
}

/// `fileCloseAllGiven` (`NppIO.cpp:1383-1458`) of `tabs`, in their order: the Document List's
/// Close Selected and Close Other files (`IDM_DOCLIST_FILESCLOSE…`, `NppCommands.cpp:366-380`).
pub(crate) fn close_given(
    tabs: Vec<Tab>,
    project: Entity<project::Project>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let plan = Plan {
        asked: tabs,
        closes: Vec::new(),
        given: true,
    };
    window
        .spawn(cx, async move |cx| close(plan, project, cx).await)
        .detach_and_log_err(cx);
}

/// `fileClose` of one tab (`NppIO.cpp:1139-1185`): an unsaved document asks `doSaveOrNot`'s
/// question unless another view shows it too (VIEW-CLOSE-1 rule 1), and the tab closes only on
/// Yes with the save done, or on No. A pinned tab closes too: `fileClose` has no pin check.
fn one_tab(
    workspace: &Workspace,
    pane: Entity<Pane>,
    item: Box<dyn ItemHandle>,
    cx: &gpui::App,
) -> Plan {
    let shown = document(item.as_ref(), cx);
    let cloned = workspace
        .panes()
        .iter()
        .filter(|other| **other != pane)
        .any(|other| {
            other
                .read(cx)
                .items()
                .any(|other| document(other.as_ref(), cx) == shown)
        });
    let tab = (pane, item);
    Plan {
        asked: if cloned {
            Vec::new()
        } else {
            vec![tab.clone()]
        },
        closes: vec![tab],
        given: false,
    }
}

struct Plan {
    /// The tabs in the order their documents are asked about.
    asked: Vec<Tab>,
    /// `fileCloseAll`'s closes, once every question is answered; empty for a given list, which
    /// closes the tabs it asked about.
    closes: Vec<Tab>,
    /// `fileCloseAllGiven`'s rules: no de-duplication, Cancel keeps what was answered.
    given: bool,
}

/// An answer to `doSaveOrNot` (`Notepad_plus.cpp:2585-2629`).
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Yes,
    No,
    Cancel,
    YesToAll,
    NoToAll,
}

async fn close(
    plan: Plan,
    project: Entity<project::Project>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let all: Vec<_> = (plan.asked.iter())
        .map(|(_, item)| item.boxed_clone())
        .collect();
    // `fileCloseAllGiven` counts the unsaved documents once, before asking
    // (`NppIO.cpp:1409-1417`); `fileClose` and `fileCloseAll` count at each question.
    let counted = if plan.given {
        Some(cx.update(|_, cx| unsaved(&all, cx))?)
    } else {
        None
    };
    let mut asking = Asking {
        all: std::rc::Rc::new(all),
        counted,
        question: Question::DoSaveOrNot,
        prompt_all: PromptAll::AskEach,
        discarded: Vec::new(),
        approvals: HashMap::new(),
    };
    let (answered, finished) = ask_each(plan.asked, &project, &mut asking, cx).await?;
    if !finished && !plan.given {
        return Ok(());
    }
    let mut closes = if plan.given { answered } else { plan.closes };
    let handle = cx.window_handle();
    loop {
        let closing = tab_ids(&closes);
        let discarded = asking.discarded.clone();
        let approvals = asking.approvals.clone();
        let outcome = rescue_and_close(
            discarded,
            &closing,
            cx,
            |survivors_set, cx| stale_tabs(&closes, survivors_set, &approvals, cx),
            |cx| {
                let tabs = closes
                    .iter()
                    .map(|(pane, item)| (pane.clone(), item.boxed_clone()))
                    .collect();
                handle
                    .update(cx, |_, window, cx| remove(tabs, window, cx))
                    .is_ok()
            },
        )
        .await;
        match outcome {
            Ok(CloseOutcome::Closed(_)) => return Ok(()),
            Ok(CloseOutcome::Stale(stale)) => {
                asking.prompt_all = PromptAll::AskEach;
                let stale_docs: HashSet<EntityId> = cx.update(|_, cx| {
                    stale
                        .iter()
                        .map(|(_, item)| {
                            let id = document(item.as_ref(), cx);
                            asking.approvals.remove(&id);
                            asking.discarded.retain(|buf| buf.entity_id() != id);
                            id
                        })
                        .collect()
                })?;
                let (reanswered, refinished) = ask_each(stale, &project, &mut asking, cx).await?;
                if !refinished {
                    if !plan.given {
                        return Ok(());
                    }
                    let approved_now: HashSet<EntityId> = cx.update(|_, cx| {
                        reanswered
                            .iter()
                            .map(|(_, item)| document(item.as_ref(), cx))
                            .collect()
                    })?;
                    let keep_open: HashSet<EntityId> =
                        stale_docs.difference(&approved_now).copied().collect();
                    cx.update(|_, cx| {
                        closes
                            .retain(|(_, item)| !keep_open.contains(&document(item.as_ref(), cx)));
                    })?;
                }
            }
            Err(error) => {
                log::error!("could not rescue discarded documents: {error:#}");
                let _ = cx
                    .update(|window, cx| rescue_error(&error, window, cx))?
                    .await;
                return Ok(());
            }
        }
    }
}

pub(crate) type Tab = (Entity<Pane>, Box<dyn ItemHandle>);

/// Approval captured for a document as [`ask_each`] passes it; verified atomically right before
/// [`remove`] so post-prompt edits or format changes can never be silently discarded.
#[derive(Clone)]
enum Approval {
    /// Clean when inspected or saved clean; must still have `!has_unsaved_edits()` at removal.
    CleanOrSaved,
    /// Explicitly discarded at this exact snapshot version and format.
    Discarded {
        snapshot: Option<BufferSnapshot>,
        format: Option<npp_core::doc::Format>,
    },
}

fn current_format(buffer: &Entity<Buffer>, cx: &App) -> Option<npp_core::doc::Format> {
    crate::documents::global(cx)
        .and_then(|documents| documents.format_of(buffer, cx))
        .and_then(|(format, _)| format)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PromptAll {
    #[default]
    AskEach,
    SaveToAll,
    NoSaveToAll,
}

/// The answers so far of one question sequence (`noSaveToAll`, `saveToAll`), and the tabs whose
/// unsaved documents `getNbDirtyBuffers` counts (`NppIO.cpp:1270`).
#[derive(Clone)]
struct Asking {
    all: std::rc::Rc<Vec<Box<dyn ItemHandle>>>,
    /// A count taken once, for `fileCloseAllGiven`.
    counted: Option<usize>,
    question: Question,
    prompt_all: PromptAll,
    discarded: Vec<Entity<Buffer>>,
    approvals: HashMap<EntityId, Approval>,
}

/// What `fileCloseAll` asks about an unsaved document.
#[derive(Clone, Copy, PartialEq)]
enum Question {
    /// `doSaveOrNot` (`NppIO.cpp:1268-1271`).
    DoSaveOrNot,
    /// Snapshot mode, the document's backup gone: `NoBackupDoSaveFile`, Yes, No and Cancel
    /// (`NppIO.cpp:1229-1254`).
    NoBackup,
}

/// How many documents of `items` are unsaved, each counted once.
fn unsaved(items: &[Box<dyn ItemHandle>], cx: &gpui::App) -> usize {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .filter(|item| dirty(item.as_ref(), cx))
        .filter(|item| seen.insert(document(item.as_ref(), cx)))
        .count()
}

/// Asks about each tab of `asked` in turn; resolves to the tabs answered and whether every one
/// was (false after Cancel or a save that did not leave its document clean).
async fn ask_each(
    asked: Vec<Tab>,
    project: &Entity<project::Project>,
    asking: &mut Asking,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<(Vec<Tab>, bool)> {
    let mut answered = Vec::new();
    for (pane, item) in asked {
        if !cx.update(|_, cx| dirty(item.as_ref(), cx))? {
            let doc = cx.update(|_, cx| document(item.as_ref(), cx))?;
            asking.approvals.insert(doc, Approval::CleanOrSaved);
            answered.push((pane, item));
            continue;
        }
        let answer = match asking.prompt_all {
            PromptAll::NoSaveToAll => Answer::No,
            PromptAll::SaveToAll => Answer::Yes,
            PromptAll::AskEach => {
                let multi = asking.question == Question::DoSaveOrNot
                    && match asking.counted {
                        Some(count) => count,
                        None => cx.update(|_, cx| unsaved(&asking.all, cx))?,
                    } > 1;
                ask(&pane, item.as_ref(), asking.question, multi, cx).await?
            }
        };
        match answer {
            Answer::Yes | Answer::YesToAll => {
                // Yes is `fileSave` (`NppIO.cpp:1277`): File › Save's refusals and questions,
                // then Zed's save. `Pane::save_item` skips a read-only item and reports success,
                // so the save counts only when the document is no longer dirty.
                let saved = crate::documents::save_document(
                    project.clone(),
                    pane.clone(),
                    item.boxed_clone(),
                    cx,
                )
                .await
                .is_ok()
                    && !cx.update(|_, cx| dirty(item.as_ref(), cx))?;
                if !saved {
                    // "Abort entire procedure" (`NppIO.cpp:1264`); a given list closes what it
                    // answered so far (`:1427`).
                    return Ok((answered, false));
                }
                if answer == Answer::YesToAll {
                    asking.prompt_all = PromptAll::SaveToAll;
                }
                let doc = cx.update(|_, cx| document(item.as_ref(), cx))?;
                asking.approvals.insert(doc, Approval::CleanOrSaved);
                answered.push((pane, item));
            }
            Answer::No | Answer::NoToAll => {
                if answer == Answer::NoToAll {
                    asking.prompt_all = PromptAll::NoSaveToAll;
                }
                let (doc, buffer, snapshot, format) = cx.update(|_, cx| {
                    let doc = document(item.as_ref(), cx);
                    let buffer = item_buffer(item.as_ref(), cx);
                    let snapshot = buffer.as_ref().map(|buf| buf.read(cx).text_snapshot());
                    let format = buffer.as_ref().and_then(|buf| current_format(buf, cx));
                    (doc, buffer, snapshot, format)
                })?;
                if let Some(buffer) = buffer {
                    asking.discarded.push(buffer);
                }
                asking
                    .approvals
                    .insert(doc, Approval::Discarded { snapshot, format });
                answered.push((pane, item));
            }
            Answer::Cancel => return Ok((answered, false)),
        }
    }
    Ok((answered, true))
}

type TabIds = HashSet<(EntityId, EntityId)>;

fn tab_ids<'a>(tabs: impl IntoIterator<Item = &'a Tab>) -> TabIds {
    tabs.into_iter()
        .map(|(pane, item)| (pane.entity_id(), item.item_id()))
        .collect()
}

fn survivors(closing: &TabIds, cx: &App) -> HashSet<EntityId> {
    let mut survivors = HashSet::new();
    for window in cx.windows() {
        if let Some(window) = window.downcast::<workspace::MultiWorkspace>() {
            let _ = window.read_with(cx, |multi, cx| {
                for workspace in multi.workspaces() {
                    for pane in workspace.read(cx).panes() {
                        survivors.extend(
                            pane.read(cx)
                                .items()
                                .filter(|item| {
                                    !closing.contains(&(pane.entity_id(), item.item_id()))
                                })
                                .map(|item| document(item.as_ref(), cx)),
                        );
                    }
                }
            });
        }
    }
    survivors
}

/// Tabs in `tabs` that would lose unapproved unsaved edits if removed now, deduplicated by
/// document. Checked synchronously in the same `cx.update` turn as [`remove`].
fn stale_tabs(
    tabs: &[Tab],
    survivors_set: &HashSet<EntityId>,
    approvals: &HashMap<EntityId, Approval>,
    cx: &App,
) -> Vec<Tab> {
    let mut stale = Vec::new();
    let mut seen = HashSet::new();
    for (pane, item) in tabs {
        if pane.read(cx).index_for_item(item.as_ref()).is_none() {
            continue;
        }
        let doc = document(item.as_ref(), cx);
        if survivors_set.contains(&doc) || !dirty(item.as_ref(), cx) {
            continue;
        }
        let approved = matches!(
            approvals.get(&doc),
            Some(Approval::Discarded { snapshot, format })
                if match (item_buffer(item.as_ref(), cx), snapshot) {
                    (Some(buffer), Some(snap)) => {
                        *snap.version() == buffer.read(cx).version()
                            && current_format(&buffer, cx) == *format
                    }
                    (None, None) => true,
                    _ => false,
                }
        );
        if !approved && seen.insert(doc) {
            stale.push((pane.clone(), item.boxed_clone()));
        }
    }
    stale
}

enum CloseOutcome<S> {
    Closed(HashSet<EntityId>),
    Stale(Vec<S>),
}

async fn rescue_and_close<S>(
    mut buffers: Vec<Entity<Buffer>>,
    closing: &TabIds,
    cx: &AsyncApp,
    find_stale: impl FnOnce(&HashSet<EntityId>, &App) -> Vec<S>,
    close_tabs: impl FnOnce(&mut App) -> bool,
) -> anyhow::Result<CloseOutcome<S>> {
    let mut batch = cx.update(|cx| {
        if !buffers.is_empty() {
            let survivors = survivors(closing, cx);
            buffers.retain(|buffer| !survivors.contains(&buffer.entity_id()));
        }
        crate::rescue::Batch::prepare(buffers, cx)
    })?;
    batch.preserve(cx).await?;
    enum Step<S> {
        Closed(Option<(HashSet<EntityId>, gpui::Task<()>)>),
        Stale(crate::rescue::Batch, Vec<S>),
        Error(crate::rescue::Batch, anyhow::Error),
    }
    let step = cx.update(|cx| {
        let survivors_set = survivors(closing, cx);
        let stale = find_stale(&survivors_set, cx);
        if !stale.is_empty() {
            return Step::Stale(batch, stale);
        }
        if let Err(error) = batch.check_current(|| survivors_set, cx) {
            return Step::Error(batch, error);
        }
        if !close_tabs(cx) {
            // The window disappeared while its drafts were being written. Keep the drafts.
            return Step::Closed(None);
        }
        Step::Closed(Some(batch.committed(cx)))
    });
    match step {
        Step::Closed(Some((rescued, retirement))) => {
            retirement.await;
            Ok(CloseOutcome::Closed(rescued))
        }
        Step::Closed(None) => Ok(CloseOutcome::Closed(HashSet::new())),
        Step::Stale(batch, stale) => {
            batch.roll_back(cx).await;
            Ok(CloseOutcome::Stale(stale))
        }
        Step::Error(batch, error) => {
            batch.roll_back(cx).await;
            Err(error)
        }
    }
}

fn rescue_error(
    error: &anyhow::Error,
    window: &mut Window,
    cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {
    window.prompt(
        PromptLevel::Warning,
        "Could not rescue discarded documents",
        Some(&format!("{error:#}")),
        &["OK"],
        cx,
    )
}

/// Closes `tabs` with no question and no reload (`Pane::remove_item`).
fn remove(tabs: Vec<Tab>, window: &mut Window, cx: &mut gpui::App) {
    for (pane, item) in tabs {
        pane.update(cx, |pane, cx| {
            pane.remove_item(item.item_id(), false, true, window, cx)
        });
    }
}

/// Shows `item` in its view and asks `question`: `doSaveOrNot`'s Yes, No and Cancel for one
/// unsaved document, with Yes to all and No to all when there are more (`IDD_DOSAVEORNOTBOX`,
/// `Notepad_plus.rc:1446-1458`), or `NoBackupDoSaveFile`'s message box.
async fn ask(
    pane: &Entity<Pane>,
    item: &dyn ItemHandle,
    question: Question,
    multi: bool,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Answer> {
    let answers: &[Answer] = if multi {
        &[
            Answer::Yes,
            Answer::No,
            Answer::Cancel,
            Answer::YesToAll,
            Answer::NoToAll,
        ]
    } else {
        &[Answer::Yes, Answer::No, Answer::Cancel]
    };
    let name = cx.update(|_, cx| full_name(item, cx))?;
    let (question_text, labels) =
        cx.update(|_, cx| crate::localization::save_question(cx, &name, multi))?;
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let prompt = cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            if let Some(index) = pane.index_for_item(item) {
                pane.activate_item(index, true, true, window, cx);
            }
        });
        // Focus makes the view the active one (`switchEditViewTo`).
        window.focus(&gpui::Focusable::focus_handle(pane.read(cx), cx), cx);
        match question {
            Question::DoSaveOrNot => {
                window.prompt(PromptLevel::Info, &question_text, None, &labels, cx)
            }
            Question::NoBackup => {
                let (_, text) = crate::localization::message(
                    cx,
                    "NoBackupDoSaveFile",
                    "Save",
                    "Your backup file cannot be found (deleted from outside).\rSave it otherwise \
                     your data will be lost\rDo you want to save file \"$STR_REPLACE$\" ?",
                    0,
                    Some(&name),
                );
                window.prompt(PromptLevel::Info, &text, None, &labels, cx)
            }
        }
    })?;
    Ok(match prompt.await {
        Ok(index) => answers.get(index).copied().unwrap_or(Answer::Cancel),
        Err(_) => Answer::Cancel,
    })
}

/// The document a tab shows: its buffer, so a clone in the other view is the same document.
fn document(item: &dyn ItemHandle, cx: &gpui::App) -> gpui::EntityId {
    item_buffer(item, cx).map_or(item.item_id(), |buffer| buffer.entity_id())
}

fn item_buffer(item: &dyn ItemHandle, cx: &App) -> Option<Entity<Buffer>> {
    item.act_as::<Editor>(cx)?
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
}

/// Notepad++'s `isDirty`: the buffer has edits since its save (ADR 0015 decision 1); Zed's own
/// `is_dirty` is false for a read-only buffer.
fn dirty(item: &dyn ItemHandle, cx: &gpui::App) -> bool {
    match item_buffer(item, cx) {
        Some(buffer) => buffer.read(cx).has_unsaved_edits(),
        None => item.is_dirty(cx),
    }
}

/// `getFullPathName`: a file's path, or the untitled document's tab name (`new 1`).
fn full_name(item: &dyn ItemHandle, cx: &gpui::App) -> String {
    item.act_as::<Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
        .and_then(|buffer| {
            let file = buffer.read(cx).file()?;
            Some(file.as_local()?.abs_path(cx).display().to_string())
        })
        .unwrap_or_else(|| item.tab_content_text(0, cx).to_string())
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::TestAppContext;

    use super::super::file::tests::{
        active_editor, funnel, reached, strings, type_text, user_folder, views, window_on_disk,
        window_with_files,
    };

    fn answer(cx: &mut TestAppContext, button: &str) {
        assert!(cx.has_pending_prompt(), "a question before {button}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn close_all_rescues_only_after_discard_commits(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let named = root.join("named.txt");
        std::fs::write(&named, "named document").expect("named fixture");
        let (window, workspace) = window_on_disk(cx, &[named]).await;
        cx.update(|cx| crate::lifecycle::init(root.clone(), false, cx));
        for text in ["first untitled é", "second untitled π"] {
            funnel(cx, window, &workspace, "IDM_FILE_NEW");
            let editor = active_editor(cx, &workspace);
            type_text(cx, window, &editor, text);
        }
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "No");
        answer(cx, "Cancel");
        assert_eq!(
            views(cx, &workspace).0[0].len(),
            3,
            "Cancel keeps both untitled documents and the named one"
        );
        let rescued = root.join("rescued");
        assert!(
            !rescued.exists()
                || std::fs::read_dir(&rescued)
                    .expect("rescue directory")
                    .count()
                    == 0,
            "Cancel creates no rescues"
        );

        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "No to all");
        assert!(
            reached(cx, |cx| workspace.read_with(cx, |workspace, cx| {
                !workspace.items(cx).any(|item| item.is_dirty(cx))
            })),
            "the discard closes every dirty document, irrespective of the blank tab"
        );
        let mut texts = std::fs::read_dir(&rescued)
            .expect("discarded untitled texts are rescued")
            .map(|file| std::fs::read_to_string(file.expect("file").path()).expect("rescue text"))
            .collect::<Vec<_>>();
        texts.sort();
        assert_eq!(
            texts,
            ["first untitled é", "second untitled π"],
            "one UTF-8 rescue for each discarded untitled document"
        );
    }

    /// Close All closes pinned tabs too (`fileCloseAll`, `NppIO.cpp:1355-1378`, closes every
    /// tab), and asks about each unsaved document once, main view first, before anything closes
    /// (`:1215-1352`): two unsaved documents in two views are two questions, and Cancel at the
    /// second keeps every tab.
    #[gpui::test]
    async fn close_all_asks_once_per_document_across_views_and_closes_pinned(
        cx: &mut TestAppContext,
    ) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        let main = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        main.update(cx, |pane, _| pane.set_pinned_count(1));
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        let c = active_editor(cx, &workspace);
        type_text(cx, window, &c, "x");
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        let b = active_editor(cx, &workspace);
        type_text(cx, window, &b, "y");
        assert_eq!(
            views(cx, &workspace).0,
            strings(&[&["a.txt", "b.txt"], &["c.txt"]])
        );

        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        let asked = |cx: &mut TestAppContext| {
            let active = active_editor(cx, &workspace);
            active.read_with(cx, |editor, cx| editor.text(cx))
        };
        assert_eq!(
            asked(cx),
            "yb",
            "the main view's document is asked about first"
        );
        answer(cx, "No");
        assert_eq!(asked(cx), "xc", "then the sub view's");
        answer(cx, "Cancel");
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            views(cx, &workspace).0,
            strings(&[&["a.txt", "b.txt"], &["c.txt"]]),
            "Cancel closes nothing"
        );

        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "No to all");
        assert!(!cx.has_pending_prompt(), "No to all asks no more");
        let (left, _) = views(cx, &workspace);
        assert_eq!(left.len(), 1, "one view is left");
        assert!(
            !left[0].iter().any(|title| title.ends_with(".txt")),
            "every document closed, the pinned one too: {left:?}"
        );
    }

    /// Close All but Pinned is one sequence over both views: Cancel at the main view's question
    /// asks nothing of the sub view and closes nothing unanswered (`fileCloseAllGiven`,
    /// `NppIO.cpp:1440-1443`; Codex review 4).
    #[gpui::test]
    async fn close_all_but_pinned_cancel_ends_both_views(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a"), ("c.txt", "c")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        let c = active_editor(cx, &workspace);
        type_text(cx, window, &c, "x");
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        let a = active_editor(cx, &workspace);
        type_text(cx, window, &a, "y");
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL_BUT_PINNED");
        answer(cx, "Cancel");
        assert!(
            !cx.has_pending_prompt(),
            "Cancel ends the close in both views"
        );
        assert_eq!(views(cx, &workspace).0, strings(&[&["a.txt"], &["c.txt"]]));
    }

    /// Yes on a read-only document with unsaved edits runs `fileSave`, which refuses it in
    /// Notepad++'s words (`NppIO.cpp:1777-1787`), and the refusal stops the close: "abort
    /// entire procedure" for Close All (`:1277-1278`), stop at that document for Close All but
    /// Pinned (`fileCloseAllGiven`, `:1440-1443`). The document never closes dirty (Codex review 5).
    #[gpui::test]
    async fn yes_on_a_read_only_edit_refuses_and_keeps_the_tab(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
        let b = active_editor(cx, &workspace);
        type_text(cx, window, &b, "y");
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        let unsaved = |cx: &mut TestAppContext| {
            b.read_with(cx, |editor, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().expect("a buffer");
                buffer.read(cx).has_unsaved_edits()
            })
        };
        assert!(unsaved(cx));
        for close in ["IDM_FILE_CLOSEALL", "IDM_FILE_CLOSEALL_BUT_PINNED"] {
            funnel(cx, window, &workspace, close);
            answer(cx, "Yes");
            assert_eq!(
                cx.pending_prompt().map(|(message, _)| message).as_deref(),
                Some("Save Failed - File is Read-Only"),
                "{close}: Yes is refused"
            );
            answer(cx, "OK");
            assert!(!cx.has_pending_prompt(), "{close}: the close stops");
            assert_eq!(
                views(cx, &workspace).0,
                strings(&[&["a.txt", "b.txt"]]),
                "{close}: the read-only document stays open"
            );
            assert!(unsaved(cx), "{close}: its edit is kept");
        }
    }

    /// Yes to all saves every unsaved document to disk through the document door, then closes
    /// them all (`NppIO.cpp:1291-1296`): the save counts once the document is clean.
    #[gpui::test]
    async fn yes_to_all_saves_to_disk_then_closes(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let paths = ["a.txt", "b.txt"].map(|name| root.join(name));
        for path in &paths {
            std::fs::write(path, "a\n").expect("write");
        }
        let (window, workspace) = window_on_disk(cx, &paths).await;
        for _ in 0..2 {
            let editor = active_editor(cx, &workspace);
            type_text(cx, window, &editor, "x");
            funnel(cx, window, &workspace, "IDM_VIEW_TAB_PREV");
        }
        assert_eq!(views(cx, &workspace).0[0].len(), 2);
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "Yes to all");
        let closed = |cx: &mut TestAppContext| {
            let (views, _) = views(cx, &workspace);
            !views.iter().flatten().any(|title| title.ends_with(".txt"))
        };
        assert!(reached(cx, closed), "{:?}", views(cx, &workspace).0);
        for path in &paths {
            assert_eq!(std::fs::read(path).expect("read"), b"xa\n", "{path:?}");
        }
    }

    /// Close All counts the unsaved documents again at each question (`getNbDirtyBuffers`,
    /// `NppIO.cpp:1270`): after Yes saved one of two, the second question is the plain Yes, No
    /// and Cancel. Left unanswered, it stops the close and keeps the edit.
    #[gpui::test]
    async fn close_all_counts_the_unsaved_documents_at_each_question(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let paths = ["a.txt", "b.txt"].map(|name| root.join(name));
        for path in &paths {
            std::fs::write(path, "a\n").expect("write");
        }
        let (window, workspace) = window_on_disk(cx, &paths).await;
        for _ in 0..2 {
            let editor = active_editor(cx, &workspace);
            type_text(cx, window, &editor, "x");
            funnel(cx, window, &workspace, "IDM_VIEW_TAB_PREV");
        }
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "Yes");
        assert!(
            reached(cx, |cx| cx.has_pending_prompt()),
            "a second question"
        );
        let offered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cx.simulate_prompt_answer("No to all")
        }))
        .is_ok();
        assert!(
            !offered,
            "one unsaved document left: Yes, No and Cancel only"
        );
        cx.run_until_parked();
        let saved = paths
            .iter()
            .filter(|path| std::fs::read(path).expect("read") == b"xa\n")
            .count();
        assert_eq!(saved, 1, "Yes saved one");
        assert_eq!(views(cx, &workspace).0[0].len(), 2, "the close stopped");
    }

    /// A document cloned into both views is one question (`uniqueBuffers`, `NppIO.cpp:1213`).
    #[gpui::test]
    async fn close_all_asks_once_for_a_clone(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        let a = active_editor(cx, &workspace);
        type_text(cx, window, &a, "x");
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        assert_eq!(views(cx, &workspace).0, strings(&[&["a.txt"], &["a.txt"]]));
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        answer(cx, "No");
        assert!(!cx.has_pending_prompt(), "one question for one document");
        let (left, _) = views(cx, &workspace);
        assert!(
            !left.iter().flatten().any(|title| title == "a.txt"),
            "{left:?}"
        );
    }

    /// One tab's close of an unsaved document the other view also shows asks nothing
    /// (`fileClose` checks `isMainSub`, `NppIO.cpp:1155`; VIEW-CLOSE-1 rule 1): only that tab
    /// closes, and the clone keeps the edit.
    #[gpui::test]
    async fn closing_one_tab_of_a_clone_asks_nothing(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        let a = active_editor(cx, &workspace);
        type_text(cx, window, &a, "x");
        funnel(cx, window, &workspace, "IDM_VIEW_CLONE_TO_ANOTHER_VIEW");
        let pane = workspace.read_with(cx, |workspace, _| workspace.panes()[0].clone());
        let item = pane.read_with(cx, |pane, _| pane.items().next().expect("a tab").item_id());
        // Deferred, as the pane's double click calls it.
        window
            .update(cx, |_, window, cx| {
                window.defer(cx, move |window, cx| {
                    super::close_tab(pane, item, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "no question for a clone");
        let (left, _) = views(cx, &workspace);
        assert_eq!(
            left.iter()
                .flatten()
                .filter(|title| *title == "a.txt")
                .count(),
            1,
            "{left:?}"
        );
    }

    /// Save All asks first while `SaveAllConfirm` is on (`fileSaveAllConfirm`,
    /// `NppIO.cpp:1907-1934`): No saves nothing, "Always yes" saves and turns the question off;
    /// the active document alone saves without one (`:1965-1968`). The fake folder's files
    /// cannot be saved, so a save shows as its refusal, which names each document tried.
    #[gpui::test]
    async fn save_all_asks_first(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        funnel(cx, window, &workspace, "IDM_VIEW_GOTO_ANOTHER_VIEW");
        let c = active_editor(cx, &workspace);
        type_text(cx, window, &c, "x");
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        let b = active_editor(cx, &workspace);
        type_text(cx, window, &b, "y");
        let question = "Are you sure you want to save all modified documents?";
        let shown = |cx: &mut TestAppContext| {
            cx.pending_prompt().map(|(message, detail)| {
                let tried = ["b.txt", "c.txt"].map(|name| detail.contains(name));
                (message, tried)
            })
        };
        let refused = |tried| Some(("Failed to save".to_owned(), tried));
        funnel(cx, window, &workspace, "IDM_FILE_SAVEALL");
        assert_eq!(
            shown(cx).map(|(message, _)| message).as_deref(),
            Some(question)
        );
        answer(cx, "No");
        assert!(!cx.has_pending_prompt(), "No saves nothing");
        funnel(cx, window, &workspace, "IDM_FILE_SAVEALL");
        answer(cx, "Always yes");
        assert_eq!(shown(cx), refused([true, true]), "Always yes saves both");
        answer(cx, "OK");
        let confirm = cx.update(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("SaveAllConfirm", None)
                .map(str::to_owned)
        });
        assert_eq!(confirm.as_deref(), Some("no"));
        funnel(cx, window, &workspace, "IDM_FILE_SAVEALL");
        assert_eq!(shown(cx), refused([true, true]), "no question once off");
        answer(cx, "OK");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change("SaveAllConfirm", None, "yes")
        });
        funnel(cx, window, &workspace, "IDM_VIEW_SWITCHTO_OTHER_VIEW");
        funnel(cx, window, &workspace, "IDM_FILE_CLOSE");
        answer(cx, "No");
        assert_eq!(active_editor(cx, &workspace), b);
        funnel(cx, window, &workspace, "IDM_FILE_SAVEALL");
        assert_eq!(
            shown(cx),
            refused([true, false]),
            "the active document alone, without a question"
        );
        answer(cx, "OK");
    }

    /// How a test closes the active tab: each way a user closes one document.
    #[derive(Clone, Copy, Debug)]
    enum Way {
        /// File › Close (`IDM_FILE_CLOSE`, `NppCommands.cpp:394-397`).
        Menu,
        /// Its default shortcut, Ctrl+W on Windows (`shortcut_table.rs`), ⌘W here.
        Key,
        /// The tab's close button (`TCN_TABDELETE`, `TabBar.cpp:1120-1132`).
        Button,
        /// A middle click on the tab (`WM_MBUTTONUP`, `TabBar.cpp:1204-1212`).
        Middle,
        /// The tab menu's Close (`tabContextMenu.xml`, `NppNotification.cpp:1104-1151`).
        TabMenu,
    }

    fn close_active(
        way: Way,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
        cx: &mut TestAppContext,
    ) {
        let ix = workspace.read_with(cx, |workspace, cx| {
            workspace.active_pane().read(cx).active_item_index()
        });
        let selector = |name: &str| -> &'static str { Box::leak(format!("{name}-{ix}").into()) };
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let none = gpui::Modifiers::none();
        match way {
            Way::Menu => funnel(cx, window, workspace, "IDM_FILE_CLOSE"),
            Way::Key => {
                cx.update(|window, cx| {
                    crate::keymap::load(cx);
                    let editor = workspace
                        .read(cx)
                        .active_item_as::<editor::Editor>(cx)
                        .expect("an editor");
                    window.focus(&gpui::Focusable::focus_handle(editor.read(cx), cx), cx);
                });
                cx.simulate_keystrokes("cmd-w");
            }
            Way::Button => {
                draw(cx);
                let at = cx
                    .debug_bounds(selector("TAB-CLOSE"))
                    .expect("the tab's close button")
                    .center();
                cx.simulate_mouse_move(at, None, none);
                draw(cx);
                cx.simulate_click(at, none);
            }
            Way::Middle => {
                draw(cx);
                let at = cx.debug_bounds(selector("TAB")).expect("the tab").center();
                cx.simulate_mouse_move(at, None, none);
                cx.simulate_mouse_down(at, gpui::MouseButton::Middle, none);
                cx.simulate_mouse_up(at, gpui::MouseButton::Middle, none);
            }
            Way::TabMenu => {
                draw(cx);
                let at = cx.debug_bounds(selector("TAB")).expect("the tab").center();
                cx.simulate_mouse_move(at, None, none);
                cx.simulate_mouse_down(at, gpui::MouseButton::Right, none);
                cx.simulate_mouse_up(at, gpui::MouseButton::Right, none);
                draw(cx);
                let at = cx
                    .debug_bounds("MENU_ITEM-Close")
                    .expect("Close is in the tab menu")
                    .center();
                cx.simulate_mouse_move(at, None, none);
                cx.simulate_click(at, none);
            }
        }
        cx.run_until_parked();
    }

    /// Every close of one dirty document is `fileClose` (`NppIO.cpp:1139-1185`), through
    /// `TCN_TABDELETE` for the tab's own closes (`NppNotification.cpp:858-877`): it asks
    /// `doSaveOrNot`'s `Save file "<path>" ?` with Yes, No and Cancel (`Notepad_plus.cpp:2585-2629`,
    /// `:2613`), never Zed's question. Cancel keeps the tab and its edit (`:1168-1170`); No closes
    /// it and leaves the file as it was, with no reload; Yes saves, then closes (`:1163-1166`).
    async fn closes_ask_notepad_s_question(way: Way, cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let paths = ["a.txt", "b.txt"].map(|name| root.join(name));
        for path in &paths {
            std::fs::write(path, "a\n").expect("write");
        }
        let (window, workspace) = window_on_disk(cx, &paths).await;
        let files = |cx: &mut TestAppContext| {
            let (views, _) = views(cx, &workspace);
            views
                .concat()
                .into_iter()
                .filter(|title| title.ends_with(".txt"))
                .map(|title| title.rsplit('/').next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        };
        let question = |path: &std::path::Path| format!("Save file \"{}\" ?", path.display());

        let b = active_editor(cx, &workspace);
        type_text(cx, window, &b, "x");
        close_active(way, window, &workspace, cx);
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(question(&paths[1])),
            "{way:?}: Notepad++'s question"
        );
        answer(cx, "Cancel");
        assert_eq!(
            files(cx),
            ["a.txt", "b.txt"],
            "{way:?}: Cancel keeps the tab"
        );
        assert!(
            b.read_with(cx, |editor, cx| editor.buffer().read(cx).is_dirty(cx)),
            "{way:?}: and its edit"
        );

        close_active(way, window, &workspace, cx);
        answer(cx, "No");
        assert!(!cx.has_pending_prompt(), "{way:?}: one question");
        assert_eq!(files(cx), ["a.txt"], "{way:?}: No closes the tab");
        assert_eq!(std::fs::read(&paths[1]).expect("read"), b"a\n", "{way:?}");

        let a = active_editor(cx, &workspace);
        type_text(cx, window, &a, "y");
        close_active(way, window, &workspace, cx);
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(question(&paths[0])),
            "{way:?}"
        );
        answer(cx, "Yes");
        assert!(
            reached(cx, |cx| files(cx).is_empty()),
            "{way:?}: Yes closes the tab: {:?}",
            files(cx)
        );
        assert_eq!(
            std::fs::read(&paths[0]).expect("read"),
            b"ya\n",
            "{way:?}: saved"
        );
        assert_eq!(std::fs::read(&paths[1]).expect("read"), b"a\n", "{way:?}");
    }

    #[gpui::test]
    async fn file_close_asks_notepad_s_question(cx: &mut TestAppContext) {
        closes_ask_notepad_s_question(Way::Menu, cx).await;
    }

    #[gpui::test]
    async fn cmd_w_asks_notepad_s_question(cx: &mut TestAppContext) {
        closes_ask_notepad_s_question(Way::Key, cx).await;
    }

    #[gpui::test]
    async fn the_close_button_asks_notepad_s_question(cx: &mut TestAppContext) {
        closes_ask_notepad_s_question(Way::Button, cx).await;
    }

    #[gpui::test]
    async fn a_middle_click_asks_notepad_s_question(cx: &mut TestAppContext) {
        closes_ask_notepad_s_question(Way::Middle, cx).await;
    }

    #[gpui::test]
    async fn the_tab_menu_s_close_asks_notepad_s_question(cx: &mut TestAppContext) {
        closes_ask_notepad_s_question(Way::TabMenu, cx).await;
    }

    #[gpui::test]
    async fn close_all_re_asks_when_passed_tab_becomes_dirty_during_prompts(
        cx: &mut TestAppContext,
    ) {
        let (_folder, root) = user_folder();
        let a_path = root.join("a.txt");
        let b_path = root.join("b.txt");
        std::fs::write(&a_path, "a\n").expect("a");
        std::fs::write(&b_path, "b\n").expect("b");
        let (window, workspace) = window_on_disk(cx, &[a_path.clone(), b_path.clone()]).await;

        let editors = workspace.read_with(cx, |workspace, cx| {
            workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>()
        });
        let a = editors
            .iter()
            .find(|e| e.read_with(cx, |e, cx| e.text(cx)) == "a\n")
            .expect("a")
            .clone();
        let b = editors
            .iter()
            .find(|e| e.read_with(cx, |e, cx| e.text(cx)) == "b\n")
            .expect("b")
            .clone();

        // Only b.txt is dirty when Close All starts; ask_each passes clean a.txt and asks about b.txt.
        type_text(cx, window, &b, "dirty-b ");
        funnel(cx, window, &workspace, "IDM_FILE_CLOSEALL");
        let (prompt, _) = cx.pending_prompt().expect("prompt for b.txt");
        assert!(prompt.contains("b.txt"), "{prompt}");

        // While b.txt's prompt is open, an edit lands in a.txt after ask_each passed it.
        a.update(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("singleton");
            buffer.update(cx, |buf, cx| buf.edit([(0..0, "post-prompt ")], None, cx));
        });
        cx.run_until_parked();

        // Answer No to b.txt: a.txt MUST NOT be silently removed; Close All must re-ask about a.txt!
        answer(cx, "No");
        let (reprompt, _) = cx
            .pending_prompt()
            .expect("Close All must re-ask about a.txt instead of silently discarding its edits");
        assert!(reprompt.contains("a.txt"), "{reprompt}");

        // Cancel preserves both tabs and a.txt's post-prompt edits.
        answer(cx, "Cancel");
        assert!(!cx.has_pending_prompt());
        assert_eq!(a.read_with(cx, |e, cx| e.text(cx)), "post-prompt a\n");
        let (left, _) = views(cx, &workspace);
        assert_eq!(left[0].len(), 2, "Cancel keeps both tabs: {left:?}");
    }

    #[gpui::test]
    async fn closing_background_clean_tab_keeps_active_tab_focused(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a\n"), ("b.txt", "b\n")]).await;
        let pane = workspace.read_with(cx, |w, _| w.active_pane().clone());
        let active_item = pane
            .read_with(cx, |p, _| p.active_item().expect("active").item_id());
        let background_item = pane.read_with(cx, |p, _| {
            p.items()
                .find(|item| item.item_id() != active_item)
                .expect("background")
                .item_id()
        });
        window
            .update(cx, |_, window, cx| {
                let pane = pane.clone();
                window.defer(cx, move |window, cx| {
                    super::close_tab(pane, background_item, window, cx);
                });
            })
            .expect("window");
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert_eq!(p.items_len(), 1);
            assert_eq!(
                p.active_item().map(|i| i.item_id()),
                Some(active_item),
                "closing an inactive tab keeps the active tab selected"
            );
        });
    }

    #[gpui::test]
    async fn closing_on_quit_resets_if_remove_panics_before_defer(cx: &mut TestAppContext) {
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cx.update(|cx| {
                super::with_closing_on_quit(cx, |_| {
                    panic!("simulated panic during remove");
                });
            });
        }));
        assert!(panicked.is_err());
        assert!(
            !cx.read(super::closing_on_quit),
            "ClosingOnQuit must not leak when remove panics before cx.defer"
        );
    }
}
