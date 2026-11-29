//! Plugins (docs/spec/10-plugins.md, ADR 0020): each enabled plugin in `<settings>/plugins/` runs
//! as a sandboxed child process (`plugin_rpc`), its `getFuncsArray` items fill the Plugins menu,
//! Tessera's notifications reach it, and its host calls are answered here on the main thread.
//! Plugins Admin enables, disables and removes plugins.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use editor::{Editor, MultiBufferOffset};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle,
    Focusable, Global, KeyBinding, PromptLevel, Window, actions,
};
use language::{Buffer, BufferEvent};
use npp_core::doc::{Applied, Eol, lf_offset};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
use plugin_rpc::folder::{self, Enabled, Installed};
use plugin_rpc::{Exit, FuncItem, Hello, HostCall, Notification, Plugin, Responder};
use safe_save::settings::Root;
use safe_save::{FileBinding, NodeIdentity};
use serde_json::{Value, json};
use ui::{Button, Label, h_flex, prelude::*, v_flex};
use workspace::{ModalView, MultiWorkspace, OpenOptions, OpenVisible, Workspace};

use crate::dialog;

mod audit;

/// The menu commands this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: Open Plugins Folder shows a folder
/// in Finder; Import plugin(s) copies a folder into the settings folder (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_SETTING_OPENPLUGINSDIR", "IDM_SETTING_IMPORTPLUGIN"];

/// The menu commands a plugin may run (`NPPM_MENUCOMMAND`): each edits, selects in or folds the
/// one document the gate authorized, in memory, where the user can undo it and saving stays the
/// user's ([`plugin_command`]). Nothing that writes to disk, touches the clipboard, starts
/// another program or opens a URL, changes settings or any app-wide or view state (Show
/// Whitespace, Show End of Line, wrap, zoom), moves tabs, closes or quits (red team P1; main
/// session decision 3, 2026-11-19).
pub(crate) const PLUGIN_COMMANDS: &[&str] = &[
    "IDM_EDIT_UNDO",
    "IDM_EDIT_REDO",
    "IDM_EDIT_DELETE",
    "IDM_EDIT_SELECTALL",
    "IDM_EDIT_BEGINENDSELECT",
    "IDM_EDIT_BEGINENDSELECT_COLUMNMODE",
    "IDM_EDIT_INS_TAB",
    "IDM_EDIT_RMV_TAB",
    "IDM_EDIT_JOIN_LINES",
    "IDM_EDIT_DUP_LINE",
    "IDM_EDIT_LINE_UP",
    "IDM_EDIT_LINE_DOWN",
    "IDM_EDIT_BLANKLINEABOVECURRENT",
    "IDM_EDIT_BLANKLINEBELOWCURRENT",
    "IDM_EDIT_REMOVE_ANY_DUP_LINES",
    "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
    "IDM_EDIT_REMOVEEMPTYLINES",
    "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
    "IDM_EDIT_SORTLINES_REVERSE_ORDER",
    "IDM_EDIT_SORTLINES_RANDOMLY",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_ASCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_DESCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_ASCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_DESCENDING",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_DESCENDING",
    "IDM_EDIT_TRIMTRAILING",
    "IDM_EDIT_TRIMLINEHEAD",
    "IDM_EDIT_TRIM_BOTH",
    "IDM_EDIT_EOL2WS",
    "IDM_EDIT_TRIMALL",
    "IDM_EDIT_TAB2SW",
    "IDM_EDIT_SW2TAB_ALL",
    "IDM_EDIT_SW2TAB_LEADING",
    "IDM_EDIT_UPPERCASE",
    "IDM_EDIT_LOWERCASE",
    "IDM_EDIT_INVERTCASE",
    "IDM_EDIT_PROPERCASE_FORCE",
    "IDM_EDIT_PROPERCASE_BLEND",
    "IDM_EDIT_SENTENCECASE_FORCE",
    "IDM_EDIT_SENTENCECASE_BLEND",
    "IDM_EDIT_RANDOMCASE",
    "IDM_EDIT_REDACT_SELECTION",
    "IDM_EDIT_MULTISELECTALL",
    "IDM_EDIT_MULTISELECTALLMATCHCASE",
    "IDM_EDIT_MULTISELECTALLWHOLEWORD",
    "IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXT",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
    "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTUNDO",
    "IDM_EDIT_MULTISELECTSSKIP",
    "IDM_EDIT_INSERT_DATETIME_SHORT",
    "IDM_EDIT_INSERT_DATETIME_LONG",
    "IDM_EDIT_INSERT_DATETIME_CUSTOMIZED",
    "IDM_FORMAT_TODOS",
    "IDM_FORMAT_TOUNIX",
    "IDM_FORMAT_TOMAC",
    "IDM_VIEW_UNFOLD_1",
    "IDM_VIEW_UNFOLD_2",
    "IDM_VIEW_UNFOLD_3",
    "IDM_VIEW_UNFOLD_4",
    "IDM_VIEW_UNFOLD_5",
    "IDM_VIEW_UNFOLD_6",
    "IDM_VIEW_UNFOLD_7",
    "IDM_VIEW_UNFOLD_8",
];

/// How long a plugin has to answer a request before it is killed (PLUG-RPC-2).
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a plugin has to exit after its stdin closes.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(100);

actions!(
    tessera,
    [
        /// Opens Plugins Admin.
        PluginsAdmin,
    ]
);

/// A plugin's menu item, by plugin folder and position in its `getFuncsArray`. Notepad++ numbers
/// it `ID_PLUGINS_CMD` + n (`PluginsManager.cpp:592`), a per-run number; the folder and
/// position stay the same across runs.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct PluginCommand {
    pub folder: String,
    pub index: usize,
}

/// The item of a plugin that is not running: nothing handles it, so it shows disabled
/// (`menus::NppMissing` does the same).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct PluginItemOff;

/// A plugin's submenu as the menu bar shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginMenu {
    pub folder: String,
    pub name: String,
    pub items: Vec<FuncItem>,
    pub live: bool,
}

enum Run {
    Stopped,
    Starting(Arc<Mutex<Launch>>),
    Running(Arc<Plugin>),
    Failed(String),
}

enum Launch {
    Pending,
    Spawned(Arc<Plugin>),
    Cancelled,
}

impl Launch {
    /// Runs `start` outside the lock, so a stop on the UI thread never waits on a slow start (a
    /// login-`PATH` folder on a stalled mount). The lock covers only the check and the
    /// publication: whichever of the start and the stop takes it second sees the other, and a
    /// start that finds its launch cancelled kills the group it made.
    fn spawn(
        launch: &Mutex<Self>,
        start: impl FnOnce() -> Result<Plugin, plugin_rpc::Error>,
    ) -> Result<Arc<Plugin>, plugin_rpc::Error> {
        let cancelled = |state: &Self| matches!(state, Self::Cancelled);
        if cancelled(&launch.lock().unwrap_or_else(PoisonError::into_inner)) {
            return Err(plugin_rpc::Error::Closed);
        }
        let plugin = Arc::new(start()?);
        let mut state = launch.lock().unwrap_or_else(PoisonError::into_inner);
        if cancelled(&state) {
            drop(state);
            plugin.kill("it was stopped while it started");
            return Err(plugin_rpc::Error::Closed);
        }
        *state = Self::Spawned(plugin.clone());
        Ok(plugin)
    }
}

impl Run {
    fn stop(&mut self) -> Option<Arc<Plugin>> {
        match std::mem::replace(self, Self::Stopped) {
            Self::Running(plugin) => Some(plugin),
            Self::Starting(launch) => {
                let mut launch = launch.lock().unwrap_or_else(PoisonError::into_inner);
                match std::mem::replace(&mut *launch, Launch::Cancelled) {
                    Launch::Spawned(plugin) => Some(plugin),
                    Launch::Pending | Launch::Cancelled => None,
                }
            }
            Self::Stopped | Self::Failed(_) => None,
        }
    }
}

struct Slot {
    folder: String,
    installed: Result<Installed, String>,
    run: Run,
    /// Its declarations from the last start; kept after a crash so its items show disabled.
    hello: Option<Hello>,
    /// A new run id ([`next_run`]) at every start and stop: events of an earlier process are
    /// dropped. 0 until the first start.
    generation: u64,
}

/// Run ids for the whole process, never reused: a slot a rescan drops and makes again cannot
/// take an id an earlier run had (red team, run identity).
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_run() -> u64 {
    RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

enum Event {
    Call {
        folder: String,
        generation: u64,
        id: Value,
        call: HostCall,
        responder: Responder,
    },
    Exited {
        folder: String,
        generation: u64,
        exit: Exit,
    },
}

pub(crate) struct Plugins {
    root: PathBuf,
    /// The settings door on `root`, opened at start-up: the enable record is written through
    /// its descriptor, never by walking `root` again. The reason when the folder could not be
    /// opened (a link on its path); Enable and Disable then fail with it.
    door: Result<Root, String>,
    /// The private copies plugins run from, in Tessera's data folder (red team P2).
    store: PathBuf,
    home: PathBuf,
    sandbox: PathBuf,
    timeout: Duration,
    /// How long a plugin's prompt may wait for the user before its call fails ([`plugin_rpc::HOLD_MAX`]).
    prompt_max: Duration,
    /// The login shell's `PATH` once read; `None` until then (ADR 0012).
    login_path: Option<Option<String>>,
    enabled: Enabled,
    /// The folders whose Enable is approving a copy off the UI thread ([`enable`]), each with
    /// its attempt's number, so only that attempt may finish it.
    enabling: HashMap<String, u64>,
    slots: Vec<Slot>,
    events: mpsc::UnboundedSender<Event>,
    window_seen: bool,
    quitting: bool,
    watched_buffers: HashSet<EntityId>,
    /// The paths the user let each plugin open, for this session (red team P1), each with the
    /// file it named when the user allowed it: only that file is granted (final review 6), until
    /// a document at the path is saved or reloaded ([`end_claims`]).
    approved: HashMap<Instance, HashMap<PathBuf, NodeIdentity>>,
    /// Who each buffer belongs to, set when the buffer is made: a plugin reads or edits only a
    /// buffer marked as the user's, as its own run's, or one granted to its run. A buffer with no
    /// mark is refused to every plugin.
    marks: HashMap<EntityId, Owner>,
    /// Each `openFile` request that is opening its path, by request number, recorded before
    /// `open_abs_path` and removed at its answer: the buffer made for one is that run's from its
    /// first moment, so the window while Zed shows its tab is closed to other plugins (red team
    /// P1, ownership). One record per request, so a request that finishes never takes another's
    /// with it (final review 3). Each record is removed by its request's [`Recorded`] guard, on
    /// every way the request ends; when its run stops first it stays, marked stopped, so a buffer
    /// its open still makes is never taken for the user's.
    pending: Rc<RefCell<HashMap<u64, Opening>>>,
    /// The last request number [`Plugins::pending`] gave.
    requests: u64,
    /// The buffers each run's allowed `openFile` reached, whoever opened them first: Allow once
    /// grants the run that buffer, not the path (main session decision 4, 2026-11-19).
    /// Each with the file allowed. A save or reload of the document ends it ([`end_claims`]).
    granted: HashMap<Instance, HashMap<EntityId, NodeIdentity>>,
    /// A run may own a buffer before its open reply also grants it. Record access once.
    audited_buffers: HashMap<Instance, HashSet<EntityId>>,
    /// The runs with an `openFile` prompt open, and those with a `showMessage` dialog open: one
    /// of each at a time per run (main session decision 6, 2026-11-19).
    prompting: HashSet<Instance>,
    messages: HashSet<Instance>,
    /// Per path, the stamp of the save or reload that last ended its claims ([`end_claims`]). An
    /// `openFile` request keeps its path's stamp from when it came in; a mark, grant or session
    /// approval it would give after the stamp moved is refused (final review 3).
    ended: HashMap<PathBuf, u64>,
    /// The last stamp [`end_claims`] gave.
    stamp: u64,
}

/// One `openFile` request between its record before Zed's open and its answer
/// ([`Plugins::pending`]).
#[derive(Clone, Debug)]
struct Opening {
    /// The canonical path it opens.
    path: PathBuf,
    /// The project of the window it opens in: only a buffer that project adds can be its open's
    /// (Codex review 4, P1).
    project: EntityId,
    run: Instance,
    /// The file the user allowed: a buffer of another file is not the run's.
    allowed: NodeIdentity,
    /// The [`Plugins::ended`] stamp of its path when the request came in.
    stamp: u64,
    /// The buffer the project added while this request was pending at its path: only that one is
    /// closed when the open reached another file than the one allowed, never one the user
    /// already had open (final review 2).
    made: Option<EntityId>,
    /// Its run stopped ([`Plugins::stop_openings`]).
    stopped: bool,
}

/// An `openFile` request's record in [`Plugins::pending`], removed when this guard goes: at the
/// request's answer, or when its task ends any other way (a closed window, a dropped task),
/// so no record outlives its request (security review of 65bac90). It reaches the map through
/// its own handle, never through the app, so it can drop while the app is borrowed.
struct Recorded {
    pending: Rc<RefCell<HashMap<u64, Opening>>>,
    request: u64,
}

impl Recorded {
    /// Removes the record now, returning it; `None` when its run stopped meanwhile.
    fn take(&self) -> Option<Opening> {
        self.pending.borrow_mut().remove(&self.request)
    }
}

impl Drop for Recorded {
    fn drop(&mut self) {
        self.take();
    }
}

/// Whose a buffer is ([`Plugins::marks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Owner {
    /// Made by anything but a plugin's `openFile`: Tessera's own open paths, a new document.
    User,
    /// Made by this run's `openFile`, for the file the user allowed: a reload onto another file
    /// takes it from the run (final review 6).
    Run(Instance, NodeIdentity),
    /// Made by a run's `openFile`, whose claim a save or reload ended ([`end_claims`]): only a
    /// new grant, after the prompt, reads it.
    Ended,
}

/// One run of a plugin: its folder and its run id, which is never reused. What the user allows
/// belongs to the run, so a restart, a disable, a rescan or a changed plugin starts with nothing
/// allowed.
type Instance = (String, u64);

impl Global for Plugins {}

impl Plugins {
    /// Writes the enable record through the settings door opened at start-up (PLUG-ENABLE-1).
    fn save_record(&mut self, enabled: Enabled) -> anyhow::Result<()> {
        let door = self.door.as_ref().map_err(|e| anyhow!("{e}"))?;
        door.create_dir(Path::new("Config"))?;
        door.write(&Enabled::relative(), &enabled.to_bytes())?;
        self.enabled = enabled;
        Ok(())
    }

    fn rescan(&mut self) {
        self.enabled = Enabled::load(&self.root);
        let found = match folder::discover(&self.root) {
            Ok(found) => found,
            Err(e) => {
                log::warn!("plugins: {e}");
                Vec::new()
            }
        };
        let mut slots = Vec::new();
        for (name, result) in found {
            let installed = result.map_err(|e| e.to_string());
            // A running plugin keeps its process across a rescan.
            if let Some(at) = self.slots.iter().position(|slot| slot.folder == name) {
                let mut slot = self.slots.remove(at);
                slot.installed = installed;
                slots.push(slot);
            } else {
                slots.push(Slot {
                    folder: name,
                    installed,
                    run: Run::Stopped,
                    hello: None,
                    generation: 0,
                });
            }
        }
        let removed = std::mem::replace(&mut self.slots, slots);
        for mut slot in removed {
            if matches!(slot.run, Run::Starting(_))
                && let Some(plugin) = slot.run.stop()
            {
                plugin.kill("its folder was removed");
            }
            self.forget(&slot.folder);
        }
    }

    fn slot(&mut self, folder: &str) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|slot| slot.folder == folder)
    }

    fn running(&self, folder: &str, generation: u64) -> Option<Arc<Plugin>> {
        self.slots.iter().find_map(|slot| match &slot.run {
            Run::Running(plugin) if slot.folder == folder && slot.generation == generation => {
                Some(plugin.clone())
            }
            _ => None,
        })
    }

    fn instance(&self, folder: &str) -> Option<Instance> {
        let slot = self.slots.iter().find(|slot| slot.folder == folder)?;
        Some((slot.folder.clone(), slot.generation))
    }

    /// Forgets the paths the user allowed `folder`'s earlier runs. The documents they opened
    /// stay marked with the old run, which matches no later one.
    fn forget(&mut self, folder: &str) {
        self.approved.retain(|run, paths| {
            if run.0 != folder {
                return true;
            }
            audit::record(run, c"session-approvals-ended", paths.len());
            false
        });
        self.granted.retain(|run, _| run.0 != folder);
        self.audited_buffers.retain(|run, buffers| {
            if run.0 != folder {
                return true;
            }
            audit::record(run, c"buffer-grants-ended", buffers.len());
            false
        });
        self.stop_openings(folder);
    }

    fn record_buffer_grant(&mut self, run: &Instance, buffer: EntityId) {
        if self
            .audited_buffers
            .entry(run.clone())
            .or_default()
            .insert(buffer)
        {
            audit::record(run, c"buffer-granted", 1);
        }
    }

    fn end_buffer_grants(&mut self, buffer: EntityId) {
        for grants in self.granted.values_mut() {
            grants.remove(&buffer);
        }
        self.audited_buffers.retain(|run, buffers| {
            if buffers.remove(&buffer) {
                audit::record(run, c"buffer-grants-ended", 1);
            }
            !buffers.is_empty()
        });
    }

    /// Marks the `openFile` records of `folder`'s runs stopped: such a request opens nothing more
    /// and grants nothing, and a buffer it still makes is no one's. The records stay until their
    /// requests end ([`Recorded`]), so such a buffer is never taken for the user's (security
    /// review of c715d23).
    fn stop_openings(&mut self, folder: &str) {
        for opening in self.pending.borrow_mut().values_mut() {
            if opening.run.0 == folder {
                opening.stopped = true;
            }
        }
    }

    /// Whether the request `request` of `run` may still open and be granted: its run is the
    /// one running and its record is not stopped.
    fn live(&self, run: &Instance, request: &Recorded) -> bool {
        self.running(&run.0, run.1).is_some()
            && request
                .pending
                .borrow()
                .get(&request.request)
                .is_some_and(|opening| !opening.stopped)
    }

    /// The stamp of the save or reload that last ended `path`'s claims; 0 before any.
    fn ended_at(&self, path: &Path) -> u64 {
        self.ended.get(path).copied().unwrap_or(0)
    }

    fn running_plugin(&self, folder: &str) -> Option<Arc<Plugin>> {
        self.slots.iter().find_map(|slot| match &slot.run {
            Run::Running(plugin) if slot.folder == folder => Some(plugin.clone()),
            _ => None,
        })
    }
}

/// The longest one host-call turn runs on the UI thread before yielding to the run loop
/// (ADR 0020, audit 0.6.0).
const HOST_TURN_BUDGET: Duration = Duration::from_millis(8);

/// Handles incoming plugin events in UI-thread turns of at most [`HOST_TURN_BUDGET`].
async fn serve<E>(
    mut received: mpsc::UnboundedReceiver<E>,
    mut handle: impl FnMut(E),
    now: impl Fn() -> std::time::Instant,
) {
    while let Some(first) = received.next().await {
        let turn = now();
        handle(first);
        while now().saturating_duration_since(turn) < HOST_TURN_BUDGET {
            match received.try_recv() {
                Ok(event) => handle(event),
                Err(_) => break,
            }
        }
        if now().saturating_duration_since(turn) >= HOST_TURN_BUDGET {
            smol::future::yield_now().await;
        }
    }
}

/// Reads `root` (`<settings>/plugins`) and installs the hooks; nothing starts until a window
/// opens. Enabled plugins run from their private copies in `store`.
pub(crate) fn init(root: PathBuf, store: PathBuf, cx: &mut App) {
    let (events, received) = mpsc::unbounded();
    let door = Root::open(&root).map_err(|e| e.to_string());
    if let Err(e) = &door {
        log::warn!("plugins: {e}");
    }
    let mut plugins = Plugins {
        root,
        door,
        store,
        home: paths::home_dir().clone(),
        sandbox: PathBuf::from(plugin_rpc::SANDBOX_EXEC),
        timeout: REQUEST_TIMEOUT,
        prompt_max: plugin_rpc::HOLD_MAX,
        login_path: None,
        enabled: Enabled::default(),
        enabling: HashMap::new(),
        slots: Vec::new(),
        events,
        window_seen: false,
        quitting: false,
        watched_buffers: HashSet::new(),
        approved: HashMap::new(),
        marks: HashMap::new(),
        pending: Rc::default(),
        requests: 0,
        granted: HashMap::new(),
        audited_buffers: HashMap::new(),
        prompting: HashSet::new(),
        messages: HashSet::new(),
        ended: HashMap::new(),
        stamp: 0,
    };
    plugins.rescan();
    cx.set_global(plugins);
    cx.spawn(async move |cx| {
        serve(
            received,
            |event| cx.update(|cx| handle(event, cx)),
            std::time::Instant::now,
        )
        .await;
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        watch(workspace, window, cx);
    })
    .detach();
    // Every buffer is marked when its project adds it, before any tab shows it. A loaded buffer
    // is made through a reservation, which `observe_new` never sees; `BufferAdded` comes in the
    // same update.
    cx.observe_new(|project: &mut project::Project, _, cx| {
        let store = project.buffer_store().clone();
        cx.subscribe(
            &store,
            |_, _, event: &project::buffer_store::BufferStoreEvent, cx| {
                if let project::buffer_store::BufferStoreEvent::BufferAdded(buffer) = event {
                    let project = cx.entity_id();
                    mark(buffer, project, cx);
                }
            },
        )
        .detach();
    })
    .detach();
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let first = cx
            .try_global::<Plugins>()
            .is_some_and(|plugins| !plugins.watched_buffers.contains(&buffer.entity_id()));
        if !first {
            return;
        }
        cx.update_global::<Plugins, _>(|plugins, _| {
            plugins.watched_buffers.insert(buffer.entity_id());
        });
        // The path the document had at its last save or reload: a Save As ends the session
        // approvals of the path it left as well as of the one it wrote.
        let mut known = path_of(&buffer, cx);
        // NPPN_FILESAVED (`NppIO.cpp:710`).
        cx.subscribe(
            &buffer,
            move |_, buffer, event: &BufferEvent, cx| match event {
                BufferEvent::Saved => {
                    end_claims(&buffer, known.take(), cx);
                    known = path_of(&buffer, cx);
                    if let Some(path) = known.clone() {
                        broadcast(&Notification::FileSaved(path), Some(&buffer), cx);
                    }
                }
                BufferEvent::Reloaded => {
                    end_claims(&buffer, known.take(), cx);
                    known = path_of(&buffer, cx);
                }
                _ => {}
            },
        )
        .detach();
    })
    .detach();
    // NPPN_SHUTDOWN (`NppBigSwitch.cpp:3009`), then one shutdown deadline for all groups.
    cx.on_app_quit(|cx| {
        broadcast(&Notification::Shutdown, None, cx);
        let stopping = cx.update_global::<Plugins, _>(|plugins, _| {
            plugins.quitting = true;
            for (run, paths) in plugins.approved.drain() {
                audit::record(&run, c"session-approvals-ended", paths.len());
            }
            for (run, buffers) in plugins.audited_buffers.drain() {
                audit::record(&run, c"buffer-grants-ended", buffers.len());
            }
            plugins.granted.clear();
            plugins
                .slots
                .iter_mut()
                .filter_map(|slot| {
                    slot.generation = next_run();
                    slot.run.stop()
                })
                .collect::<Vec<_>>()
        });
        cx.background_spawn(async move {
            Plugin::shutdown_all(stopping.iter().map(Arc::as_ref), SHUTDOWN_GRACE);
        })
    })
    .detach();
}

/// Marks a buffer the moment `project` adds it: the run whose `openFile` is opening its path in
/// that project, or else the user ([`Plugins::marks`]). A request pending in another window never
/// claims it: each project builds its own buffer of a file.
fn mark(buffer: &Entity<Buffer>, project: EntityId, cx: &mut App) {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return;
    };
    let id = buffer.entity_id();
    // Every request pending at the buffer's path, as given or canonical, in its project, oldest
    // first.
    let mut openers: Vec<(u64, Opening)> = Vec::new();
    if !plugins.pending.borrow().is_empty()
        && let Some(path) = path_of(buffer, cx).map(PathBuf::from)
    {
        let real = std::fs::canonicalize(&path).ok();
        openers = plugins
            .pending
            .borrow()
            .iter()
            .filter(|(_, opening)| {
                opening.project == project
                    && (opening.path == path || Some(&opening.path) == real.as_ref())
            })
            .map(|(request, opening)| (*request, opening.clone()))
            .collect();
        openers.sort_by_key(|(request, _)| *request);
    }
    let bound = file_identity(buffer, cx);
    // Whether the request may still claim the buffer: its run did not stop, and no save or
    // reload of the path since the request came in ended what it would claim.
    let fresh =
        |opening: &Opening| !opening.stopped && opening.stamp == plugins.ended_at(&opening.path);
    let owner = match openers
        .iter()
        .find(|(_, opening)| fresh(opening) && bound == Some(opening.allowed))
    {
        Some((_, opening)) => Some(Owner::Run(opening.run.clone(), opening.allowed)),
        None if openers.is_empty() => Some(Owner::User),
        None if openers.iter().any(|(_, opening)| !fresh(opening)) => Some(Owner::Ended),
        // Another file than the one allowed, opened at the allowed path: no one's, so no plugin
        // reads it, and the open that made it is refused (final review 6).
        None => None,
    };
    cx.update_global::<Plugins, _>(|plugins, _| {
        let mut pending = plugins.pending.borrow_mut();
        for (request, _) in &openers {
            if let Some(opening) = pending.get_mut(request) {
                opening.made = Some(id);
            }
        }
        drop(pending);
        match owner {
            Some(owner) => {
                if let Owner::Run(run, _) = &owner {
                    plugins.record_buffer_grant(run, id);
                }
                plugins.marks.insert(id, owner);
            }
            None => {
                plugins.marks.remove(&id);
            }
        }
    });
    cx.observe_release(buffer, move |_, cx| {
        if cx.has_global::<Plugins>() {
            cx.update_global::<Plugins, _>(|plugins, _| {
                plugins.end_buffer_grants(id);
                plugins.watched_buffers.remove(&id);
            });
        }
    })
    .detach();
}

/// The first window starts every enabled plugin (Notepad++ loads them at startup,
/// `Notepad_plus.cpp:540`); each window reports opened and activated documents.
fn watch(workspace: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>) {
    let first = cx
        .try_global::<Plugins>()
        .is_some_and(|plugins| !plugins.window_seen);
    if first {
        cx.update_global::<Plugins, _>(|plugins, _| plugins.window_seen = true);
        let folders: Vec<String> = cx
            .global::<Plugins>()
            .slots
            .iter()
            .map(|slot| slot.folder.clone())
            .collect();
        for folder in folders {
            start(&folder, cx);
        }
    }
    let _ = workspace;
    cx.subscribe(
        &cx.entity(),
        |workspace, _, event: &workspace::Event, cx| {
            match event {
                // NPPN_BUFFERACTIVATED (`Notepad_plus.cpp:7060`).
                workspace::Event::ActiveItemChanged => {
                    let buffer = active_buffer(workspace, cx);
                    let path = buffer.as_ref().and_then(|buffer| path_of(buffer, cx));
                    broadcast(&Notification::BufferActivated(path), buffer.as_ref(), cx);
                }
                // NPPN_FILEOPENED (`NppIO.cpp:506`).
                workspace::Event::ItemAdded { item } => {
                    if let Some(buffer) = item
                        .act_as::<Editor>(cx)
                        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                        && let Some(path) = path_of(&buffer, cx)
                    {
                        broadcast(&Notification::FileOpened(path), Some(&buffer), cx);
                    }
                }
                _ => {}
            }
        },
    )
    .detach();
}

/// A later launch's `-pluginMessage=` (`COPYDATA_PARAMS`, `NppBigSwitch.cpp:930-937`): every
/// running plugin gets NPPN_CMDLINEPLUGINMSG.
pub(crate) fn command_line_message(message: &str, cx: &App) {
    broadcast(
        &Notification::CmdLinePluginMsg(message.to_owned()),
        None,
        cx,
    );
}

/// NPPN_FILEBEFORESAVE (`NppIO.cpp:700`), from the save door before it encodes the buffer.
pub(crate) fn before_save(buffer: &Entity<Buffer>, path: &Path, cx: &App) {
    broadcast(
        &Notification::FileBeforeSave(path.to_string_lossy().into_owned()),
        Some(buffer),
        cx,
    );
}

/// Sends `notification` to every running plugin. One about a document (`about`) names it only
/// to a run that may read it ([`may_read`], security review): another run is told the active
/// document changed with no path, and is not told of the rest.
fn broadcast(notification: &Notification, about: Option<&Entity<Buffer>>, cx: &App) {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return;
    };
    for slot in &plugins.slots {
        let Run::Running(plugin) = &slot.run else {
            continue;
        };
        let told = match about {
            Some(buffer) if !may_read(&slot.folder, buffer, cx) => match notification {
                Notification::BufferActivated(_) => Notification::BufferActivated(None),
                _ => continue,
            },
            _ => notification.clone(),
        };
        if let Err(e) = plugin.notify(&told) {
            log::debug!("plugins: {} not notified: {e}", slot.folder);
        }
    }
}

/// A save, Save As or reload of `buffer` finished: every run's claim on it ends, the opener's,
/// every grant, and every "Allow for this session" of its path (`before`, the path it had until
/// then, and the one it has now). A plugin that still needs the document asks again through the
/// consent prompt; a claim never moves to the file a save wrote or a reload read, even when that
/// is the same file (ADR 0020, final review 6 and final review 2).
fn end_claims(buffer: &Entity<Buffer>, before: Option<String>, cx: &mut App) {
    let id = buffer.entity_id();
    if !cx.has_global::<Plugins>() {
        return;
    }
    // Approvals are kept by the canonical path `open_file` resolved.
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in before.into_iter().chain(path_of(buffer, cx)) {
        let path = PathBuf::from(path);
        if let Ok(real) = std::fs::canonicalize(&path) {
            paths.push(real);
        }
        paths.push(path);
    }
    cx.update_global::<Plugins, _>(|plugins, _| {
        plugins.stamp += 1;
        for path in &paths {
            plugins.ended.insert(path.clone(), plugins.stamp);
        }
        for (run, approved) in &mut plugins.approved {
            let before = approved.len();
            approved.retain(|path, _| !paths.contains(path));
            audit::record(run, c"session-approvals-ended", before - approved.len());
        }
        if let Some(mark) = plugins.marks.get_mut(&id)
            && matches!(mark, Owner::Run(..))
        {
            *mark = Owner::Ended;
        }
        plugins.end_buffer_grants(id);
    });
}

/// The file `buffer`'s document is bound to: the one Tessera read or wrote for it (ADR 0018).
fn file_identity(buffer: &Entity<Buffer>, cx: &App) -> Option<NodeIdentity> {
    match crate::documents::global(cx)?.binding_of(buffer.entity_id())? {
        FileBinding::File { file, .. } => Some(file),
        _ => None,
    }
}

/// The file at `path` as `openFile`'s prompt names it, looked at (`lstat`) and never opened
/// before the user answers: only a regular file, not a link, FIFO, device or socket
/// (final review 6).
fn consent_identity(path: &Path) -> Option<NodeIdentity> {
    let found = std::fs::symlink_metadata(path).ok()?;
    found
        .file_type()
        .is_file()
        .then(|| NodeIdentity::of_metadata(&found))
}

/// The file at `path`, opened `O_RDONLY | O_NOFOLLOW | O_NONBLOCK` (so a FIFO or device does not
/// block the open) and kept only when `fstat` finds the regular file the user allowed. The caller
/// holds it until Zed's open of the path completes (final review 2).
fn allowed_file(path: &Path, expected: NodeIdentity) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let found = file.metadata().ok()?;
    (found.file_type().is_file() && NodeIdentity::of_metadata(&found) == expected).then_some(file)
}

fn path_of(buffer: &Entity<Buffer>, cx: &App) -> Option<String> {
    let buffer = buffer.read(cx);
    let file = buffer.file()?.as_local()?;
    Some(file.abs_path(cx).to_string_lossy().into_owned())
}

fn active_buffer(workspace: &Workspace, cx: &App) -> Option<Entity<Buffer>> {
    workspace
        .active_item_as::<Editor>(cx)?
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
}

/// Starts `folder` when it is installed and enabled, from its private copy once the copy's tree
/// hashes to what the user approved (PLUG-ENABLE-1); otherwise nothing runs, and a copy that
/// changed is named in its slot.
fn start(folder: &str, cx: &mut App) {
    // `-noPlugin` (`Notepad_plus_Window.cpp:90-91`, `PluginsManager::disable`): none starts.
    if crate::commands::launch_flags::flags(cx).is_some_and(|line| line.no_plugin) {
        return;
    }
    let launch_message = crate::commands::launch_flags::launch_plugin_message(cx);
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return;
    };
    if plugins.quitting {
        return;
    }
    let Some(slot) = plugins.slots.iter().find(|slot| slot.folder == folder) else {
        return;
    };
    if slot.installed.is_err() || !plugins.enabled.lists(folder) {
        return;
    }
    let copy = match plugins.enabled.verify(folder, &plugins.store) {
        Ok(copy) => copy,
        Err(e) => {
            log::warn!("plugins: {folder} not started: {e}");
            let why = e.to_string();
            cx.update_global::<Plugins, _>(|plugins, _| {
                if let Some(slot) = plugins.slot(folder) {
                    slot.run = Run::Failed(why);
                }
            });
            crate::menus::refresh(cx);
            return;
        }
    };
    let config = plugin_rpc::Config {
        executable: copy.executable,
        dir: copy.dir,
        config_dir: plugins.root.join("Config"),
        home: plugins.home.clone(),
        path: None,
        sandbox: plugins.sandbox.clone(),
        hold_max: plugins.prompt_max,
    };
    let timeout = plugins.timeout;
    let (enabled, store) = (plugins.enabled.clone(), plugins.store.clone());
    let events = plugins.events.clone();
    let login = plugins.login_path.clone();
    let folder = folder.to_owned();
    let launch = Arc::new(Mutex::new(Launch::Pending));
    let generation = cx.update_global::<Plugins, _>(|plugins, _| {
        let slot = plugins.slot(&folder).expect("the slot just found");
        if matches!(slot.run, Run::Starting(_))
            && let Some(plugin) = slot.run.stop()
        {
            plugin.kill("it was restarted during its handshake");
        }
        slot.generation = next_run();
        slot.run = Run::Starting(launch.clone());
        let generation = slot.generation;
        plugins.forget(&folder);
        generation
    });
    let login_task = match login {
        Some(path) => gpui::Task::ready(path),
        None => {
            let read = cx.background_spawn(crate::ai_panel::login_path());
            let limit = cx
                .background_executor()
                .timer(crate::ai_panel::LOGIN_SHELL_LIMIT);
            cx.background_spawn(async move {
                smol::future::or(read, async {
                    limit.await;
                    None
                })
                .await
            })
        }
    };
    cx.spawn(async move |cx| {
        let path = login_task.await;
        cx.update(|cx| {
            cx.update_global::<Plugins, _>(|plugins, _| plugins.login_path = Some(path.clone()))
        });
        let config = plugin_rpc::Config { path, ..config };
        let (calls, exits) = (events.clone(), events);
        let (call_folder, exit_folder) = (folder.clone(), folder.clone());
        let started = cx
            .background_spawn(async move {
                // Checked again right before the spawn, under the lock Enable and Disable take to
                // change the copy (main session decision 5, 2026-11-19): what starts is the copy,
                // executable and interpreter the user approved.
                let store_held = folder::store_lock();
                let copy = enabled
                    .verify(&exit_folder, &store)
                    .map_err(|e| plugin_rpc::Error::Spawn(e.to_string()))?;
                let config = plugin_rpc::Config {
                    executable: copy.executable,
                    dir: copy.dir,
                    ..config
                };
                let on_call = move |id, call, responder| {
                    calls
                        .unbounded_send(Event::Call {
                            folder: call_folder.clone(),
                            generation,
                            id,
                            call,
                            responder,
                        })
                        .ok();
                };
                let on_exit = move |exit| {
                    exits
                        .unbounded_send(Event::Exited {
                            folder: exit_folder,
                            generation,
                            exit,
                        })
                        .ok();
                };
                let plugin = Launch::spawn(&launch, || Plugin::start(&config, on_call, on_exit))?;
                drop(store_held);
                let hello = plugin
                    .hello(timeout)
                    .await
                    .inspect_err(|_| plugin.shutdown(SHUTDOWN_GRACE))?;
                Ok::<_, plugin_rpc::Error>((plugin, hello))
            })
            .await;
        cx.update(|cx| started_or_failed(&folder, generation, started, launch_message, cx));
    })
    .detach();
}

fn started_or_failed(
    folder: &str,
    generation: u64,
    started: Result<(Arc<Plugin>, Hello), plugin_rpc::Error>,
    launch_message: Option<String>,
    cx: &mut App,
) {
    let current = cx
        .try_global::<Plugins>()
        .and_then(|plugins| plugins.slots.iter().find(|slot| slot.folder == folder))
        .is_some_and(|slot| slot.generation == generation);
    if !current {
        return;
    }
    match started {
        Ok((plugin, hello)) => {
            cx.update_global::<Plugins, _>(|plugins, _| {
                if let Some(slot) = plugins.slot(folder) {
                    slot.run = Run::Running(plugin.clone());
                    slot.hello = Some(hello);
                }
            });
            crate::keymap::load(cx);
            // NPPN_CMDLINEPLUGINMSG to a run the launch started, before its NPPN_READY
            // (`Notepad_plus_Window.cpp:113-120`, then `:356`).
            if let Some(message) = launch_message {
                plugin.notify(&Notification::CmdLinePluginMsg(message)).ok();
            }
            // NPPN_READY (`Notepad_plus_Window.cpp:356`) to a plugin that starts later, too.
            plugin.notify(&Notification::Ready).ok();
            crate::menus::refresh(cx);
        }
        Err(error) => failed(folder, error.to_string(), cx),
    }
}

/// The plugin stopped on its own or was killed: named, its items disabled, Restart offered
/// (`PluginsManager::pluginCrashAlert`, `PluginsManager.cpp:662`).
fn failed(folder: &str, why: String, cx: &mut App) {
    cx.update_global::<Plugins, _>(|plugins, _| {
        if let Some(slot) = plugins.slot(folder) {
            slot.run = Run::Failed(why.clone());
        }
        plugins.forget(folder);
    });
    // Its keys go with it (red team P3).
    crate::keymap::load(cx);
    crate::menus::refresh(cx);
    let name = shown_name(&display_name(folder, cx), NAME_MAX);
    let why = shown_text(&why, MESSAGE_MAX);
    let folder = folder.to_owned();
    with_window(cx, move |_, window, cx| {
        let detail = format!("{why}\n\nIts commands are disabled until it is restarted.");
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("The plugin \"{name}\" stopped"),
            Some(&detail),
            &["Restart", "OK"],
            cx,
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| start(&folder, cx));
            }
        })
        .detach();
    });
}

fn display_name(folder: &str, cx: &App) -> String {
    cx.try_global::<Plugins>()
        .and_then(|plugins| plugins.slots.iter().find(|slot| slot.folder == folder))
        .and_then(|slot| slot.hello.as_ref().map(|hello| hello.name.clone()))
        .unwrap_or_else(|| folder.to_owned())
}

/// The keys of every running plugin's items (`PluginsManager.cpp:596-603`), mapped as
/// Notepad++'s menu keys are (CMD-MAC-1); a key another command already has stays with it.
/// `keymap::load` binds them last, so a plugin that stops or is disabled loses its keys when
/// the keymap is loaded again (red team P3).
pub(crate) fn bindings(cx: &App) -> Vec<KeyBinding> {
    let file = crate::user_shortcuts::shortcuts(cx);
    let mut bindings: Vec<KeyBinding> = Vec::new();
    for item in items(cx) {
        // The Shortcut Mapper's key for it, else the plugin's own (SHORT-PLUGIN-1).
        let combo = npp_core::shortcut_mapper::plugin_key(&file, &item);
        let Some(chord) =
            npp_core::keys::map(combo, npp_core::keys::OptionLayout::TypesCharacters).bound()
        else {
            continue;
        };
        let keystroke = chord.keystroke();
        let action = PluginCommand {
            folder: item.module.clone(),
            index: item.internal_id as usize,
        };
        let Ok(binding) = KeyBinding::load(&keystroke, Box::new(action), None, false, None, cx)
        else {
            continue;
        };
        let taken = cx
            .key_bindings()
            .borrow()
            .bindings()
            .chain(bindings.iter())
            .any(|other| other.keystrokes() == binding.keystrokes());
        if taken {
            log::info!(
                "plugins: {}'s key {keystroke} belongs to another command",
                item.module
            );
            continue;
        }
        bindings.push(binding);
    }
    bindings
}

/// The running plugins' menu commands, as the Shortcut Mapper's Plugin commands tab lists them
/// (`getPluginCommandList`, `PluginsManager.cpp:580-603`): each with its folder, its index in the
/// plugin's menu (separators counted) and the key the plugin asks for (no key when it asks none).
pub(crate) fn items(cx: &App) -> Vec<npp_core::shortcut_mapper::PluginItem> {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for slot in &plugins.slots {
        let (Run::Running(_), Some(hello)) = (&slot.run, &slot.hello) else {
            continue;
        };
        for (index, item) in hello.items.iter().enumerate() {
            let FuncItem::Command { name, shortcut, .. } = item else {
                continue;
            };
            let key = shortcut
                .as_ref()
                .map_or(npp_core::shortcut_mapper::NO_KEY, |shortcut| {
                    npp_core::shortcuts::KeyCombo {
                        ctrl: shortcut.ctrl,
                        alt: shortcut.alt,
                        shift: shortcut.shift,
                        key: match shortcut
                            .key
                            .strip_prefix('F')
                            .and_then(|n| n.parse::<u8>().ok())
                        {
                            Some(n) => 0x70 + n - 1,
                            None => shortcut.key.as_bytes()[0],
                        },
                    }
                });
            items.push(npp_core::shortcut_mapper::PluginItem {
                module: slot.folder.clone(),
                internal_id: index as u32,
                name: name.clone(),
                key,
            });
        }
    }
    items
}

/// Runs `f` on the active workspace window, or the first one.
fn with_window(
    cx: &mut App,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
) -> bool {
    let window = cx
        .active_window()
        .and_then(|window| window.downcast::<MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .iter()
                .find_map(|window| window.downcast::<MultiWorkspace>())
        });
    let Some(window) = window else { return false };
    window
        .update(cx, |multi, window, cx| {
            multi
                .workspace()
                .clone()
                .update(cx, |workspace, cx| f(workspace, window, cx))
        })
        .is_ok()
}

fn handle(event: Event, cx: &mut App) {
    match event {
        Event::Exited {
            folder,
            generation,
            exit,
        } => {
            let current = cx
                .try_global::<Plugins>()
                .and_then(|plugins| plugins.slots.iter().find(|slot| slot.folder == folder))
                .is_some_and(|slot| {
                    slot.generation == generation && matches!(slot.run, Run::Running(_))
                });
            if current {
                let why = match exit {
                    Exit::Killed(why) => format!("Tessera stopped it: {why}."),
                    Exit::Ended(Some(code)) => format!("It exited with code {code}."),
                    Exit::Ended(None) => "It was ended by a signal.".to_owned(),
                };
                failed(&folder, why, cx);
            }
        }
        Event::Call {
            folder,
            generation,
            id,
            call,
            responder,
        } => {
            let Some(plugin) = cx
                .try_global::<Plugins>()
                .and_then(|plugins| plugins.running(&folder, generation))
            else {
                responder.respond(id, Err("The plugin is not running".into()));
                return;
            };
            let answered = with_window(cx, |workspace, window, cx| {
                host_call(
                    workspace,
                    call,
                    &folder,
                    plugin.clone(),
                    id.clone(),
                    window,
                    cx,
                );
            });
            if !answered {
                plugin.respond(id, Err("Tessera has no window".into()));
            }
        }
    }
}

/// Answers one host call (PLUG-HOST-1).
fn host_call(
    workspace: &mut Workspace,
    call: HostCall,
    folder: &str,
    plugin: Arc<Plugin>,
    id: Value,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let name = &display_name(folder, cx);
    let answer = match call {
        HostCall::OpenFile { path } => {
            open_file(folder, name, path, plugin, id, window, cx);
            return;
        }
        HostCall::ShowMessage { title, text } => {
            // The title is Tessera's, naming the folder the user installed; what the plugin
            // wrote is only the secondary text, cleaned and capped (security review).
            let heading = format!("Message from plugin \"{}\"", shown_name(folder, NAME_MAX));
            let title = shown_name(&title, NAME_MAX);
            let text = shown_text(&text, MESSAGE_MAX);
            let detail = if title.is_empty() {
                text
            } else {
                format!("{title}\n\n{text}")
            };
            // One dialog per run at a time (main session decision 6, 2026-11-19); answered at
            // once, so a message left open does not run out the plugin's deadline.
            match cx.try_global::<Plugins>().and_then(|p| p.instance(folder)) {
                None => Err("the plugin is not installed".to_owned()),
                Some(run) if cx.global::<Plugins>().messages.contains(&run) => {
                    Err("a message from this plugin is already open".to_owned())
                }
                Some(run) => {
                    cx.update_global::<Plugins, _>(|plugins, _| {
                        plugins.messages.insert(run.clone())
                    });
                    let shown =
                        window.prompt(PromptLevel::Info, &heading, Some(&detail), &["OK"], cx);
                    cx.spawn(async move |_, cx| {
                        shown.await.ok();
                        cx.update(|cx| {
                            cx.update_global::<Plugins, _>(|plugins, _| {
                                plugins.messages.remove(&run)
                            })
                        });
                    })
                    .detach();
                    Ok(Value::Null)
                }
            }
        }
        HostCall::MenuCommand { id: value } => match command_by_value(MAIN_MENU, value) {
            Some(command) if !PLUGIN_COMMANDS.contains(&command.name) => Err(format!(
                "{} is refused: a plugin may run only commands that edit the active document \
                 in memory",
                command.name
            )),
            Some(command) => plugin_command(workspace, folder, command, window, cx),
            None => Err(format!("{value} is not a menu command")),
        },
        call => document_call(workspace, folder, call, window, cx).map_err(|e| format!("{e:#}")),
    };
    plugin.respond(id, answer);
}

/// `NPPM_MENUCOMMAND` for an allowed command, on the active document's editor once the gate
/// passes it, and on nothing else (main session decision 3, 2026-11-19): a command Zed performs
/// is called on that editor entity, never dispatched to whatever has focus (a search field, say);
/// one Tessera performs works on the active editor, the one just checked, in the same update.
/// Not recorded into a macro the user is recording.
fn plugin_command(
    workspace: &mut Workspace,
    folder: &str,
    command: CommandId,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    use editor::actions as zed;
    let editor = workspace
        .active_item_as::<Editor>(cx)
        .ok_or("no document is active")?;
    let buffer = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .ok_or("the active editor is not one document")?;
    if !may_read(folder, &buffer, cx) {
        return Err(NOT_YOURS.to_owned());
    }
    let next = |replace_newest| zed::SelectNext { replace_newest };
    let done = editor.update(cx, |editor, cx| {
        match command.name {
            "IDM_EDIT_UNDO" => editor.undo(&zed::Undo, window, cx),
            "IDM_EDIT_REDO" => editor.redo(&zed::Redo, window, cx),
            "IDM_EDIT_DELETE" => editor.delete(&zed::Delete, window, cx),
            "IDM_EDIT_SELECTALL" => editor.select_all(&zed::SelectAll, window, cx),
            "IDM_EDIT_MULTISELECTUNDO" => {
                editor.undo_selection(&zed::UndoSelection, window, cx);
            }
            // EDIT-SEL-2: with `multiSelection` off these add no selection.
            "IDM_EDIT_MULTISELECTALL"
            | "IDM_EDIT_MULTISELECTNEXT"
            | "IDM_EDIT_MULTISELECTSSKIP"
                if cx.has_global::<editor::NoMultipleSelection>() =>
            {
                crate::edit_keys::select_word_at_newest(editor, window, cx);
            }
            "IDM_EDIT_MULTISELECTALL" => {
                return Some(editor.select_all_matches(&zed::SelectAllMatches, window, cx));
            }
            "IDM_EDIT_MULTISELECTNEXT" => {
                return Some(editor.select_next(&next(false), window, cx));
            }
            "IDM_EDIT_MULTISELECTSSKIP" => {
                return Some(editor.select_next(&next(true), window, cx));
            }
            _ => return None,
        }
        Some(Ok(()))
    });
    match done {
        Some(done) => done.map(|()| Value::Null).map_err(|e| format!("{e:#}")),
        None if crate::menus::performs_own(command) => {
            crate::menus::perform_own(workspace, command, window, cx).detach_and_log_err(cx);
            Ok(Value::Null)
        }
        None => Err(format!("{} is not performed for plugins", command.name)),
    }
}

/// `NPPM_DOOPEN`, after the user allows this plugin that path: once, or for this run of the
/// plugin (red team P1). The prompt names the plugin by its folder, which the user controls,
/// and the path a link resolves to.
fn open_file(
    folder: &str,
    name: &str,
    path: String,
    plugin: Arc<Plugin>,
    id: Value,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        plugin.respond(id, Err("the plugin is not installed".into()));
        return;
    };
    let Some(instance) = plugins.instance(folder) else {
        plugin.respond(id, Err("the plugin is not installed".into()));
        return;
    };
    if plugins.prompting.contains(&instance) {
        plugin.respond(id, Err("this plugin already has a prompt open".into()));
        return;
    }
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        plugin.respond(id, Err("openFile needs an absolute path".into()));
        return;
    }
    // Before the user is asked, one answer whatever is wrong, so a plugin cannot probe paths.
    let Ok(path) = std::fs::canonicalize(&path) else {
        plugin.respond(id, Err(NOT_ALLOWED.into()));
        return;
    };
    let stamp = plugins.ended_at(&path);
    // The file the user allows, or allowed for this session: what the open must reach. A session
    // approval of a file no longer at the path (a save wrote a new one) is dropped and asked again.
    let seen = consent_identity(&path);
    let allowed = cx.try_global::<Plugins>().and_then(|plugins| {
        plugins
            .approved
            .get(&instance)
            .and_then(|paths| paths.get(&path).copied())
    });
    let allowed = match allowed {
        Some(identity) if Some(identity) == seen => Some(identity),
        Some(_) => {
            cx.update_global::<Plugins, _>(|plugins, _| {
                if let Some(paths) = plugins.approved.get_mut(&instance)
                    && paths.remove(&path).is_some()
                {
                    audit::record(&instance, c"session-approvals-ended", 1);
                }
            });
            None
        }
        None => None,
    };
    let expected = match allowed {
        Some(identity) => identity,
        None => match seen {
            Some(identity) => identity,
            None => {
                plugin.respond(id, Err(NOT_ALLOWED.into()));
                return;
            }
        },
    };
    let allowed = allowed.is_some();
    // The plugin waits on this prompt: once it is shown, the deadline of the request the plugin
    // is serving pauses until the user answers, for at most `prompt_max`; then the call fails
    // with no answer and a later answer does nothing (main session decision 6, 2026-11-19).
    let prompt_max = cx.global::<Plugins>().prompt_max;
    let asked = (!allowed).then(|| {
        cx.update_global::<Plugins, _>(|plugins, _| plugins.prompting.insert(instance.clone()));
        // CFG-DEV-8: the path as the link prompt shows a link, so a bidi override or filler in a
        // file name cannot make it read as another file.
        let shown = crate::links::shown(&path.to_string_lossy());
        let mut detail = shown.text;
        if shown.hidden {
            detail.push_str("\n\nThe path contains hidden characters, shown encoded.");
        }
        if shown.shortened {
            detail.push_str("\n\nThis path was shortened.");
        }
        detail.push_str(&format!(
            "\n\nIt calls itself \"{}\".",
            shown_name(name, NAME_MAX)
        ));
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!(
                "The plugin \"{}\" wants to open a file",
                shown_name(folder, NAME_MAX)
            ),
            Some(&detail),
            &["Cancel", "Allow once", "Allow for this session", "Deny"],
            cx,
        );
        let hold = plugin.hold();
        let limit = cx.background_executor().timer(prompt_max);
        (hold, answer, limit)
    });
    cx.spawn_in(window, async move |workspace, cx| {
        // Allow once is this open only; Allow for this session keeps the path for this run.
        let keep = match asked {
            None => false,
            Some((hold, asked, limit)) => {
                let answer = smol::future::or(async { Some(asked.await) }, async {
                    limit.await;
                    None
                })
                .await;
                drop(hold);
                cx.update(|_, cx| {
                    cx.update_global::<Plugins, _>(|plugins, _| plugins.prompting.remove(&instance))
                })
                .ok();
                let Some(answer) = answer else {
                    audit::record(&instance, c"open-timed-out", 1);
                    let refusal =
                        format!("no answer: the user did not answer within {prompt_max:?}");
                    plugin.respond(id, Err(refusal));
                    return;
                };
                match answer {
                    Ok(1) => false,
                    Ok(2) => true,
                    _ => {
                        audit::record(&instance, c"open-not-approved", 1);
                        let refusal = format!("the user did not allow opening {}", path.display());
                        plugin.respond(id, Err(refusal));
                        return;
                    }
                }
            }
        };
        // A run that stopped while its prompt was open gets nothing (decision 4).
        let current = cx
            .update(|_, cx| {
                cx.try_global::<Plugins>()
                    .and_then(|plugins| plugins.running(&instance.0, instance.1))
                    .is_some()
            })
            .unwrap_or(false);
        if !current {
            return;
        }
        let changed = || {
            format!(
                "{} is not the file the user allowed: it changed on disk since",
                path.display()
            )
        };
        // A save or reload of the document since this request came in ended every claim on it,
        // this request's too (final review 3).
        let ended = || {
            format!(
                "{} was saved or reloaded while the plugin was opening it; open it again",
                path.display()
            )
        };
        // Held until Zed's open completes, so the allowed file cannot be freed and its inode
        // reused meanwhile; a FIFO or device swapped in after the `lstat` is refused here,
        // before Zed opens the path (final review 2, ADR 0020 residual risks).
        let Some(held) = allowed_file(&path, expected) else {
            plugin.respond(id, Err(changed()));
            return;
        };
        let request = workspace.update(cx, |workspace, cx| {
            let project = workspace.project().entity_id();
            cx.update_global::<Plugins, _>(|plugins, _| {
                if plugins.ended_at(&path) != stamp {
                    return None;
                }
                // Before the open: the buffer it makes is this run's from its first moment.
                plugins.requests += 1;
                let opening = Opening {
                    path: path.clone(),
                    project,
                    run: instance.clone(),
                    allowed: expected,
                    stamp,
                    made: None,
                    stopped: false,
                };
                let request = plugins.requests;
                plugins.pending.borrow_mut().insert(request, opening);
                Some(Recorded {
                    pending: plugins.pending.clone(),
                    request,
                })
            })
        });
        let recorded = match request {
            Ok(Some(request)) => request,
            Ok(None) => {
                plugin.respond(id, Err(ended()));
                return;
            }
            Err(e) => {
                plugin.respond(id, Err(format!("{e:#}")));
                return;
            }
        };
        #[cfg(test)]
        let _alive = if let Ok(Some((gate, alive))) = cx.update(|_, cx| {
            cx.has_global::<Gates>()
                .then(|| {
                    cx.update_global::<Gates, _>(|gates, _| {
                        Some((gates.open.take()?, gates.alive.clone()))
                    })
                })
                .flatten()
        }) {
            gate.await.ok();
            Some(alive)
        } else {
            None
        };
        let opening = workspace.update_in(cx, |workspace, window, cx| {
            // A run that stopped meanwhile opens nothing.
            if !cx.global::<Plugins>().live(&instance, &recorded) {
                return None;
            }
            let options = OpenOptions {
                visible: Some(OpenVisible::None),
                ..Default::default()
            };
            #[cfg(test)]
            if let Some(hook) = cx.try_global::<BeforeOpen>() {
                (hook.0)();
            }
            // The allowed file itself, as a document: a session or workspace file never loads
            // the files it lists, which the user did not allow (review 5, P1).
            let as_document =
                crate::documents::global(cx).map(|documents| documents.open_as_document(&path));
            Some((
                workspace.open_abs_path(path.clone(), options, window, cx),
                as_document,
            ))
        });
        let opened = match opening {
            Ok(Some((open, _as_document))) => open.await.map_err(|e| format!("{e:#}")),
            Ok(None) => return,
            Err(e) => Err(format!("{e:#}")),
        };
        drop(held);
        #[cfg(test)]
        if let Ok(Some(gate)) = cx.update(|_, cx| {
            cx.has_global::<Gates>()
                .then(|| cx.update_global::<Gates, _>(|gates, _| gates.landing.take()))
                .flatten()
        }) {
            gate.await.ok();
        }
        let answer = workspace
            .update_in(cx, |workspace, window, cx| {
                // The buffer the allowed open reached is this run's, whoever opened it first.
                let buffer = opened.as_ref().ok().and_then(|item| {
                    item.act_as::<Editor>(cx)
                        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                });
                // Granted only when its file is the one the user allowed (checked again now
                // that Zed has read it).
                let same = buffer
                    .as_ref()
                    .is_some_and(|buffer| file_identity(buffer, cx) == Some(expected));
                let (made, fresh) = cx.update_global::<Plugins, _>(|plugins, _| {
                    // A stopped run gets nothing, as a save or reload since the request ends it.
                    let fresh =
                        plugins.live(&instance, &recorded) && plugins.ended_at(&path) == stamp;
                    let opening = recorded.take();
                    if let Some(buffer) = buffer.as_ref().filter(|_| same) {
                        if fresh {
                            let granted = plugins.granted.entry(instance.clone()).or_default();
                            granted.insert(buffer.entity_id(), expected);
                            plugins.record_buffer_grant(&instance, buffer.entity_id());
                            if keep {
                                let paths = plugins.approved.entry(instance.clone()).or_default();
                                if paths.insert(path.clone(), expected) != Some(expected) {
                                    audit::record(&instance, c"session-approved", 1);
                                }
                            }
                        } else if let Some(mark) = plugins.marks.get_mut(&buffer.entity_id())
                            && matches!(mark, Owner::Run(run, _) if *run == instance)
                        {
                            *mark = Owner::Ended;
                            let id = buffer.entity_id();
                            let explicit = plugins
                                .granted
                                .get(&instance)
                                .and_then(|grants| grants.get(&id))
                                == Some(&expected);
                            if !explicit
                                && let Some(audited) = plugins.audited_buffers.get_mut(&instance)
                                && audited.remove(&id)
                            {
                                audit::record(&instance, c"buffer-grants-ended", 1);
                            }
                        }
                    }
                    // Made by this request, and by no other still pending, which decides the tab
                    // itself when it answers.
                    let made = opening
                        .and_then(|opening| opening.made)
                        .is_some_and(|made| {
                            buffer
                                .as_ref()
                                .is_some_and(|buffer| buffer.entity_id() == made)
                                && !plugins
                                    .pending
                                    .borrow()
                                    .values()
                                    .any(|other| other.made == Some(made))
                        });
                    (made, fresh)
                });
                // Another file: the tab this request made is closed, unsaved and unread by any
                // plugin (it has no mark); a document the user already had open stays.
                if !same
                    && made
                    && let Ok(item) = &opened
                {
                    let item = item.item_id();
                    let pane = workspace
                        .panes()
                        .iter()
                        .find(|pane| pane.read(cx).items().any(|held| held.item_id() == item))
                        .cloned();
                    if let Some(pane) = pane {
                        pane.update(cx, |pane, cx| {
                            pane.close_item_by_id(item, workspace::SaveIntent::Skip, window, cx)
                        })
                        .detach_and_log_err(cx);
                    }
                }
                match opened {
                    Ok(_) if same && fresh => Ok(json!(true)),
                    Ok(_) if same => Err(ended()),
                    Ok(_) => Err(changed()),
                    Err(e) => Err(e),
                }
            })
            .unwrap_or_else(|e| Err(format!("{e:#}")));
        plugin.respond(id, answer);
    })
    .detach();
}

/// Tests: runs right before `openFile`'s `open_abs_path`, after every check Tessera makes first.
#[cfg(test)]
pub(crate) struct BeforeOpen(pub Box<dyn Fn()>);

#[cfg(test)]
impl Global for BeforeOpen {}

/// Tests: holds an `openFile` at a point of its open until the test sends on the gate. Each gate
/// is taken by the first request that reaches it.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Gates {
    /// After the request is recorded as pending, before Zed's open.
    pub open: Option<futures::channel::oneshot::Receiver<()>>,
    /// After Zed's open returns, before the open's answer is decided.
    pub landing: Option<futures::channel::oneshot::Receiver<()>>,
    /// Held by the request that took `open` until its task ends, however it ends.
    pub alive: Rc<()>,
}

#[cfg(test)]
impl Global for Gates {}

/// The most characters of a plugin's name, folder or message title [`shown_text`] keeps.
const NAME_MAX: usize = 64;
/// The most characters of a plugin's message text [`shown_text`] keeps.
const MESSAGE_MAX: usize = 1024;

/// A name or title a plugin controls, shown in a prompt (spoofing): printable ASCII, every other
/// character percent-encoded (`links::ascii_shown`), at most `max` characters.
fn shown_name(name: &str, max: usize) -> String {
    crate::links::ascii_shown(name)
        .0
        .chars()
        .take(max)
        .collect()
}

/// Text a plugin controls, shown in a prompt (red team P1, spoofing): only [`shown_char`]s, so
/// no control (a line break included), format (bidirectional overrides among them), separator or
/// other space character survives; at most `max` characters.
fn shown_text(name: &str, max: usize) -> String {
    name.chars().filter(|&c| shown_char(c)).take(max).collect()
}

/// A character a prompt shows as itself: a letter, mark, number, punctuation, symbol or the
/// plain space (an allowlist, so a new control or format character is never shown).
fn shown_char(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    c == ' '
        || matches!(
            get_general_category(c),
            G::UppercaseLetter
                | G::LowercaseLetter
                | G::TitlecaseLetter
                | G::ModifierLetter
                | G::OtherLetter
                | G::NonspacingMark
                | G::SpacingMark
                | G::EnclosingMark
                | G::DecimalNumber
                | G::LetterNumber
                | G::OtherNumber
                | G::ConnectorPunctuation
                | G::DashPunctuation
                | G::OpenPunctuation
                | G::ClosePunctuation
                | G::InitialPunctuation
                | G::FinalPunctuation
                | G::OtherPunctuation
                | G::MathSymbol
                | G::CurrencySymbol
                | G::ModifierSymbol
                | G::OtherSymbol
        )
}

/// The one answer to an `openFile` refused before the user is asked: it tells the plugin nothing
/// about the path (final review 6).
const NOT_ALLOWED: &str = "not allowed";

/// The one refusal of a call on a document the plugin may not touch.
const NOT_YOURS: &str =
    "another plugin opened this document; the user did not allow it for this one";

/// Whether `folder`'s current run may read or change `buffer`: one marked as the user's, or
/// one this run opened or was allowed (red team P1). A buffer with no mark is refused.
fn may_read(folder: &str, buffer: &Entity<Buffer>, cx: &App) -> bool {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return false;
    };
    let Some(instance) = plugins.instance(folder) else {
        return false;
    };
    // A run's claim holds only while the document is bound to the file the user allowed.
    let bound = file_identity(buffer, cx);
    match plugins.marks.get(&buffer.entity_id()) {
        None => false,
        Some(Owner::User) => true,
        Some(Owner::Run(opener, allowed)) if *opener == instance => bound == Some(*allowed),
        Some(Owner::Run(..) | Owner::Ended) => {
            plugins
                .granted
                .get(&instance)
                .and_then(|granted| granted.get(&buffer.entity_id()))
                .is_some_and(|allowed| bound == Some(*allowed))
                || path_of(buffer, cx).is_some_and(|path| {
                    plugins
                        .approved
                        .get(&instance)
                        .and_then(|paths| paths.get(Path::new(&path)))
                        .is_some_and(|allowed| bound == Some(*allowed))
                })
        }
    }
}

fn command_by_value(entries: &'static [MenuEntry], value: u32) -> Option<CommandId> {
    entries.iter().find_map(|entry| match entry {
        MenuEntry::Popup(_, items) => command_by_value(items, value),
        MenuEntry::Item(_, id) if id.value == value => Some(*id),
        _ => None,
    })
}

/// Maps LF byte offsets in `rope` to Notepad++ view byte offsets without copying the document's
/// text. Precomputes the sorted LF offsets of breaks whose CR LF presence differs from `eol` once
/// so every probe (including binary search in [`lf_offset`]) runs in O(log N) time.
struct ViewOffsets<'a> {
    rope: &'a rope::Rope,
    eol: Eol,
    flipped: Vec<usize>,
}

impl<'a> ViewOffsets<'a> {
    fn new(rope: &'a rope::Rope, eol: Eol, exceptions: &[(usize, Eol)]) -> Self {
        let flipped = exceptions
            .iter()
            .filter(|&&(_, ending)| (ending == Eol::Windows) != (eol == Eol::Windows))
            .map(|&(at, _)| at)
            .collect();
        Self { rope, eol, flipped }
    }

    fn to_view(&self, offset: usize) -> usize {
        let offset = offset.min(self.rope.len());
        let flip = self.flipped.partition_point(|&at| at < offset);
        let crlf_before = if self.eol == Eol::Windows {
            self.rope.offset_to_point(offset).row as usize - flip
        } else {
            flip
        };
        offset + crlf_before
    }
}

/// The calls on the active document. Offsets are bytes of the document as Notepad++ holds it,
/// each break with its own bytes (`commands::document_view`).
fn document_call(
    workspace: &mut Workspace,
    folder: &str,
    call: HostCall,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> anyhow::Result<Value> {
    if call == HostCall::GetCurrentPath {
        // NPPM_GETFULLCURRENTPATH: the file's path, or an untitled document's name. A file's
        // path is gated like every call on the document; only an editor of one buffer with no
        // file gives its tab's name ungated. Any other item (a panel, a multi-buffer, a tab that
        // is no editor) gives "".
        let Some(item) = workspace.active_item(cx) else {
            return Ok(json!(""));
        };
        let Some(buffer) = active_buffer(workspace, cx) else {
            return Ok(json!(""));
        };
        if buffer.read(cx).file().is_none() {
            return Ok(json!(item.tab_content_text(0, cx).to_string()));
        }
        return match path_of(&buffer, cx) {
            Some(path) if may_read(folder, &buffer, cx) => Ok(json!(path)),
            Some(_) => Err(anyhow!(NOT_YOURS)),
            None => Ok(json!("")),
        };
    }
    let editor = workspace
        .active_item_as::<Editor>(cx)
        .context("no document is active")?;
    let buffer = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .context("the active editor is not one document")?;
    // One gate for every call on the active document (red team P1).
    if !may_read(folder, &buffer, cx) {
        return Err(anyhow!(NOT_YOURS));
    }
    let selection = |editor: &Entity<Editor>, cx: &mut Context<Workspace>| {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let newest = editor.selections.newest::<MultiBufferOffset>(&display);
            (newest.start.0, newest.end.0)
        })
    };
    match call {
        HostCall::GetText => {
            let (_, eol, exceptions) = crate::commands::document_format(&buffer, cx);
            let snapshot = buffer.read(cx).text_snapshot();
            let rope = snapshot.as_rope();
            let view_len = ViewOffsets::new(rope, eol, &exceptions).to_view(rope.len());
            if view_len > plugin_rpc::MAX_RECORD {
                return Err(anyhow!(
                    "the answer is over {} bytes",
                    plugin_rpc::MAX_RECORD
                ));
            }
            let (_, _, view, _) = crate::commands::document_view(&buffer, cx);
            Ok(json!(view))
        }
        HostCall::GetSelection => {
            let (start, end) = selection(&editor, cx);
            let (_, eol, exceptions) = crate::commands::document_format(&buffer, cx);
            let snapshot = buffer.read(cx).text_snapshot();
            let offsets = ViewOffsets::new(snapshot.as_rope(), eol, &exceptions);
            Ok(json!({
                "start": offsets.to_view(start),
                "end": offsets.to_view(end),
            }))
        }
        HostCall::SetSelection { start, end } => {
            let (_, eol, exceptions) = crate::commands::document_format(&buffer, cx);
            let snapshot = buffer.read(cx).text_snapshot();
            let rope = snapshot.as_rope();
            let offsets = ViewOffsets::new(rope, eol, &exceptions);
            let to_lf = |at: usize| {
                lf_offset(|offset| offsets.to_view(offset), rope.len(), at)
                    .filter(|&lf| rope.is_char_boundary(lf))
                    .ok_or_else(|| anyhow!("{at} is not a character position of the document"))
            };
            let (anchor, caret) = (to_lf(start)?, to_lf(end)?);
            editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(anchor)..MultiBufferOffset(caret)])
                });
            });
            Ok(Value::Null)
        }
        HostCall::ReplaceSelection { text: inserted } => {
            let (start, end) = selection(&editor, cx);
            let documents = crate::documents::global(cx).context("no document registry")?;
            let format = documents
                .format_of(&buffer, cx)
                .and_then(|(format, _)| format)
                .context("the document's format is not known")?;
            let snapshot = buffer.read(cx).text_snapshot();
            let mode = format.eol.unwrap_or(Eol::Unix);
            let applied = Applied::replacing(start..end, &inserted, &format.exceptions, mode);
            let written = applied.edits.first().map_or(0, |(_, lf)| lf.len());
            documents
                .apply_view_edits(&buffer, &snapshot, &format, &applied, cx)
                .map_err(|refusal| anyhow!("{refusal}"))?;
            // SCI_REPLACESEL leaves the caret after the new text.
            let caret = MultiBufferOffset(start + written);
            editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([caret..caret])
                });
            });
            Ok(Value::Null)
        }
        HostCall::GetCurrentPath
        | HostCall::OpenFile { .. }
        | HostCall::MenuCommand { .. }
        | HostCall::ShowMessage { .. } => Err(anyhow!("not a document call")),
    }
}

/// Runs a plugin's menu item (`PluginsManager::runPluginCommand`, `PluginsManager.cpp:644`). An
/// error the plugin answers is shown; a crash or timeout is handled by its exit.
pub(crate) fn run_item(
    command: &PluginCommand,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Task<()> {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return gpui::Task::ready(());
    };
    let Some(plugin) = plugins.running_plugin(&command.folder) else {
        return gpui::Task::ready(());
    };
    let answer = plugin.run_command(command.index, plugins.timeout);
    let name = shown_name(&display_name(&command.folder, cx), NAME_MAX);
    cx.spawn_in(window, async move |_, cx| {
        if let Err(plugin_rpc::Error::Remote { message, .. }) = answer.await {
            let message = shown_text(&message, MESSAGE_MAX);
            cx.update(|window, cx| {
                let shown = window.prompt(
                    PromptLevel::Warning,
                    &format!("The plugin \"{name}\" reported an error"),
                    Some(&message),
                    &["OK"],
                    cx,
                );
                cx.background_spawn(shown).detach();
            })
            .ok();
        }
    })
}

/// The Plugins menu's plugin submenus: enabled plugins that answered `getFuncsArray`.
pub(crate) fn menus(cx: &App) -> Vec<PluginMenu> {
    let Some(plugins) = cx.try_global::<Plugins>() else {
        return Vec::new();
    };
    plugins
        .slots
        .iter()
        .filter_map(|slot| {
            let hello = slot.hello.as_ref()?;
            let live = match &slot.run {
                Run::Running(_) => true,
                Run::Failed(_) => false,
                Run::Stopped | Run::Starting(_) => return None,
            };
            Some(PluginMenu {
                folder: slot.folder.clone(),
                name: hello.name.clone(),
                items: hello.items.clone(),
                live,
            })
        })
        .collect()
}

/// Settings › Plugins › Open Plugins Folder (`NppCommands.cpp:3488-3496`): the folder in Finder,
/// made first when it is missing. Settings › Import › Import plugin(s)...: [`import_command`].
pub(crate) fn run_menu(
    name: &str,
    _: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> crate::commands::Done {
    if name == "IDM_SETTING_IMPORTPLUGIN" {
        import_command(window, cx);
        return crate::commands::done();
    }
    debug_assert_eq!(name, "IDM_SETTING_OPENPLUGINSDIR");
    let Some(root) = cx
        .try_global::<Plugins>()
        .map(|plugins| plugins.root.clone())
    else {
        return crate::commands::done();
    };
    if let Err(e) = std::fs::create_dir_all(&root) {
        return gpui::Task::ready(Err(anyhow!("{}: {e}", root.display())));
    }
    cx.open_with_system(&root);
    crate::commands::done()
}

/// Settings › Import › Import plugin(s)... (`IDM_SETTING_IMPORTPLUGIN`, `NppCommands.cpp:3429-3447`)
/// for one chosen folder: Notepad++ copies each chosen DLL into `plugins\<name>\`
/// (`addNppPlugins`, `Notepad_plus.cpp:7298-7343`); Tessera copies a plugin folder into
/// `plugins/<name>` of the settings folder `settings`, through its door (PLUG-DIR-1). The folder
/// must be a valid plugin with a name the plugins folder lists; a link or special file anywhere
/// in it is refused before anything is written, and so is a name already there. Each entry goes
/// in exclusively, the manifest last, so a copy cut short is listed as not valid. Nothing is
/// enabled or started. Returns the name.
pub(crate) fn import(
    settings: &safe_save::settings::Root,
    source: &Path,
) -> anyhow::Result<String> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.starts_with('.'))
        .filter(|name| {
            !folder::RESERVED
                .iter()
                .any(|reserved| reserved.eq_ignore_ascii_case(name))
        })
        .with_context(|| {
            format!(
                "{} is not a name the plugins folder lists",
                source.display()
            )
        })?
        .to_owned();
    folder::read_plugin(source)
        .with_context(|| format!("{} is not a Tessera plugin", source.display()))?;
    let tree = folder::read_tree(source)?;
    let plugins = Path::new("plugins");
    let dir = plugins.join(&name);
    settings.create_dir(plugins)?;
    if !settings.create_dir(&dir)? {
        anyhow::bail!("a plugin named {name} is already installed");
    }
    let manifest = Path::new("plugin.toml");
    let (last, entries): (Vec<_>, Vec<_>) = tree.into_iter().partition(
        |entry| matches!(entry, folder::TreeEntry::File { path, .. } if path == manifest),
    );
    for entry in entries.into_iter().chain(last) {
        let written = match entry {
            folder::TreeEntry::Folder(path) => settings.create_dir(&dir.join(&path))?,
            folder::TreeEntry::File {
                path,
                bytes,
                executable,
            } => {
                let rel = dir.join(&path);
                let seeded = if executable {
                    settings.seed_executable(&rel, &bytes)?
                } else {
                    settings.seed(&rel, &bytes)?
                };
                seeded == safe_save::settings::Seeded::Written
            }
        };
        if !written {
            anyhow::bail!("{} appeared while {name} was imported", dir.display());
        }
    }
    Ok(name)
}

/// [`import`] for each chosen folder, then the plugins folder read again: each imported plugin is
/// listed disabled, and an enable record left for its name (a folder deleted outside Tessera)
/// is dropped, so nothing runs until the user enables it in Plugins Admin (PLUG-ENABLE-1).
/// Returns the folders imported and those refused, with why.
pub(crate) fn import_folders(
    paths: &[PathBuf],
    cx: &mut App,
) -> (Vec<String>, Vec<(PathBuf, anyhow::Error)>) {
    let mut refused = Vec::new();
    let Some(root) = cx
        .try_global::<Plugins>()
        .map(|plugins| plugins.root.clone())
    else {
        return (Vec::new(), Vec::new());
    };
    let door = root
        .parent()
        .context("the plugins folder has no settings folder")
        .and_then(|settings| Ok(safe_save::settings::Root::open(settings)?));
    let door = match door {
        Ok(door) => door,
        Err(e) => {
            let reason = e.to_string();
            let refused = paths
                .iter()
                .map(|p| (p.clone(), anyhow!("{reason}")))
                .collect();
            return (Vec::new(), refused);
        }
    };
    let mut imported = Vec::new();
    for path in paths {
        match import(&door, path) {
            Ok(name) => imported.push(name),
            Err(e) => refused.push((path.clone(), e)),
        }
    }
    cx.update_global::<Plugins, _>(|plugins, _| plugins.rescan());
    for name in &imported {
        if cx.global::<Plugins>().enabled.lists(name)
            && let Err(e) = disable(name, cx)
        {
            log::warn!("plugins: {name}: {e}");
        }
    }
    crate::menus::refresh(cx);
    (imported, refused)
}

/// Settings › Import › Import plugin(s)...: the native panel, folders only, several at once, then
/// [`import_folders`]. Notepad++ then asks for a restart (`NppCommands.cpp:3436-3445`); Tessera
/// names Plugins Admin, where an imported plugin is enabled.
/// The panel starts in the open and save folder (FILE-DIR-1; `addNppPlugins`,
/// `Notepad_plus.cpp:7298-7300`).
pub(crate) fn import_command(window: &mut Window, cx: &mut Context<Workspace>) {
    let paths = crate::commands::file::open_panel(
        gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Import".into()),
        },
        cx,
    );
    cx.spawn_in(window, async move |_, cx| {
        let Some(paths) = paths.await.ok().and_then(Result::ok).flatten() else {
            return anyhow::Ok(());
        };
        let (imported, refused) = cx.update(|_, cx| import_folders(&paths, cx))?;
        let mut detail = Vec::new();
        if !imported.is_empty() {
            detail.push(format!(
                "Imported {}. Enable it in Plugins Admin to run it.",
                imported.join(", ")
            ));
        }
        detail.extend(
            refused
                .iter()
                .map(|(path, why)| format!("{}: {why:#}", path.display())),
        );
        let answer = cx.update(|window, cx| {
            window.prompt(
                if refused.is_empty() {
                    PromptLevel::Info
                } else {
                    PromptLevel::Warning
                },
                "Import plugin(s)",
                Some(&detail.join("\n")),
                &["OK"],
                cx,
            )
        })?;
        answer.await.ok();
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Enables `folder`: copies its folder into the private store and hashes the copy's tree and
/// interpreter off the UI thread (bounded by `folder::TREE_MAX` and `TREE_ENTRIES_MAX`), then
/// saves the record and starts the copy. A Disable while the copy is approved wins: the approval
/// is dropped. A second Enable meanwhile is refused.
pub(crate) fn enable(folder: &str, cx: &mut App) -> gpui::Task<anyhow::Result<()>> {
    let found = cx.update_global::<Plugins, _>(|plugins, _| {
        plugins.rescan();
        let installed = plugins
            .slots
            .iter()
            .find(|slot| slot.folder == folder)
            .and_then(|slot| slot.installed.clone().ok())
            .with_context(|| format!("{folder} is not a valid plugin"))?;
        if plugins.enabling.contains_key(folder) {
            anyhow::bail!("{folder} is already being enabled");
        }
        let attempt = next_run();
        plugins.enabling.insert(folder.to_owned(), attempt);
        anyhow::Ok((installed, plugins.store.clone(), attempt))
    });
    let (installed, store, attempt) = match found {
        Ok(found) => found,
        Err(e) => return gpui::Task::ready(Err(e)),
    };
    let copy = store.join(folder);
    let approving = cx.background_spawn(async move {
        let roots: Vec<&Path> = plugin_rpc::SYSTEM_ROOTS.iter().map(Path::new).collect();
        folder::approve(&installed, &store, &roots)
    });
    let folder = folder.to_owned();
    cx.spawn(async move |cx| {
        let approval = approving.await;
        cx.update(|cx| {
            let started = cx.update_global::<Plugins, _>(|plugins, _| {
                if plugins.enabling.get(&folder) != Some(&attempt) {
                    // Disabled meanwhile: the copy just made is not the user's choice any more.
                    if approval.is_ok() && !plugins.enabling.contains_key(&folder) {
                        let _store = folder::store_lock();
                        if let Err(e) = std::fs::remove_dir_all(&copy) {
                            log::warn!("plugins: {}: {e}", copy.display());
                        }
                    }
                    return Ok(false);
                }
                plugins.enabling.remove(&folder);
                let mut enabled = plugins.enabled.clone();
                enabled.enable(&folder, approval?);
                plugins.save_record(enabled)?;
                audit::record(&(folder.clone(), 0), c"plugin-enabled", 1);
                anyhow::Ok(true)
            })?;
            if started {
                start(&folder, cx);
            }
            Ok(())
        })
    })
}

/// Disables `folder`: the record forgets it, its process is told to shut down and stopped
/// (unload is a process exit), and its private copy is deleted.
pub(crate) fn disable(folder: &str, cx: &mut App) -> anyhow::Result<()> {
    let copy = cx
        .try_global::<Plugins>()
        .map(|plugins| plugins.store.join(folder));
    let plugin = cx.update_global::<Plugins, _>(|plugins, _| {
        let mut enabled = plugins.enabled.clone();
        let was_enabled = enabled.lists(folder);
        enabled.disable(folder);
        plugins.save_record(enabled)?;
        plugins.enabling.remove(folder);
        plugins.forget(folder);
        if was_enabled {
            audit::record(&(folder.to_owned(), 0), c"plugin-disabled", 1);
        }
        let slot = plugins.slot(folder);
        anyhow::Ok(slot.and_then(|slot| {
            slot.generation = next_run();
            slot.hello = None;
            if let Run::Running(plugin) = &slot.run {
                plugin.notify(&Notification::Shutdown).ok();
            }
            slot.run.stop()
        }))
    })?;
    // Tessera's own copy in its own store, deleted now so a quick Enable's new copy is never
    // the one deleted; a running process keeps its open files until it exits. Under the store
    // lock, which a start holds from its last check to its spawn.
    if let Some(copy) = copy {
        let _store = folder::store_lock();
        if std::fs::symlink_metadata(&copy).is_ok()
            && let Err(e) = std::fs::remove_dir_all(&copy)
        {
            log::warn!("plugins: {}: {e}", copy.display());
        }
    }
    if let Some(plugin) = plugin {
        cx.background_spawn(async move { plugin.shutdown(SHUTDOWN_GRACE) })
            .detach();
    }
    crate::keymap::load(cx);
    crate::menus::refresh(cx);
    Ok(())
}

/// Disables `folder` and moves its folder to the Trash by descriptor (red team P2): the plugins
/// folder is opened once with no link in its path, before anything is written; the enable record
/// is written through that descriptor and the entry named in its own listing is moved from it,
/// never replacing anything in the Trash ([`safe_save::trash_entry`]; main session decision 7,
/// 2026-11-19). Returns where it went.
pub(crate) fn remove(folder: &str, cx: &mut App) -> gpui::Task<anyhow::Result<PathBuf>> {
    let Some((root, trash)) = cx
        .try_global::<Plugins>()
        .map(|plugins| (plugins.root.clone(), plugins.home.join(".Trash")))
    else {
        return gpui::Task::ready(Err(anyhow!("no plugins")));
    };
    let dir = match folder::open_root(&root) {
        Ok(dir) => dir,
        Err(e) => return gpui::Task::ready(Err(e.into())),
    };
    if let Err(e) = disable(folder, cx) {
        return gpui::Task::ready(Err(e));
    }
    let folder = folder.to_owned();
    let moving = cx.background_spawn(async move {
        use std::os::fd::AsFd as _;
        safe_save::trash_entry(dir.as_fd(), &root, &folder, &trash)
            .with_context(|| format!("{folder} was not moved to the Trash"))
    });
    cx.spawn(async move |cx| {
        let moved = moving.await;
        cx.update(|cx| {
            cx.update_global::<Plugins, _>(|plugins, _| plugins.rescan());
            crate::menus::refresh(cx);
        });
        moved
    })
}

/// Plugins Admin (`IDM_SETTING_PLUGINADM`): the installed plugins with Enable, Disable and
/// Remove. Notepad++'s Available and Updates tabs list plugins from the network
/// (`pluginsAdmin.cpp`); they stay disabled, since nothing reaches the network.
pub(crate) struct Admin {
    focus: FocusHandle,
    error: Option<SharedString>,
}

pub(crate) fn open_admin(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    cx.update_global::<Plugins, _>(|plugins, _| plugins.rescan());
    dialog::open(workspace, window, cx, |_, cx| Admin {
        focus: cx.focus_handle(),
        error: None,
    });
}

impl Admin {
    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn act(&mut self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.error = result.err().map(|e| format!("{e:#}").into());
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for Admin {}

impl ModalView for Admin {}

impl Focusable for Admin {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Admin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<(String, String, bool, bool)> = cx
            .try_global::<Plugins>()
            .map(|plugins| {
                plugins
                    .slots
                    .iter()
                    .map(|slot| {
                        let enabled = plugins.enabled.lists(&slot.folder);
                        let state = match (&slot.installed, &slot.run) {
                            (Err(why), _) => format!("Not valid: {why}"),
                            (Ok(_), Run::Running(_)) => "Running".to_owned(),
                            (Ok(_), Run::Starting(_)) => "Starting".to_owned(),
                            (Ok(_), Run::Failed(why)) => format!("Stopped: {why}"),
                            (Ok(_), Run::Stopped) if enabled => "Enabled".to_owned(),
                            (Ok(_), Run::Stopped) => "Disabled".to_owned(),
                        };
                        let running = matches!(slot.run, Run::Running(_) | Run::Starting(_));
                        (
                            slot.folder.clone(),
                            state,
                            enabled && running,
                            slot.installed.is_ok(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut list = v_flex().gap_1();
        if rows.is_empty() {
            list = list.child(Label::new("No plugin is installed."));
        }
        for (folder, state, on, valid) in rows {
            let toggle = {
                let folder = folder.clone();
                Button::new(
                    SharedString::from(format!("toggle-{folder}")),
                    if on { "Disable" } else { "Enable" },
                )
                .disabled(!valid)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if on {
                        let result = disable(&folder, cx);
                        this.act(result, cx);
                        return;
                    }
                    let enabling = enable(&folder, cx);
                    cx.spawn(async move |this, cx| {
                        let result = enabling.await;
                        this.update(cx, |this, cx| this.act(result, cx)).ok();
                    })
                    .detach();
                }))
            };
            let remove_button = {
                let folder = folder.clone();
                Button::new(SharedString::from(format!("remove-{folder}")), "Remove").on_click(
                    cx.listener(move |_, _, window, cx| {
                        let detail = format!("\"{folder}\" will be moved to the Trash.");
                        let answer = window.prompt(
                            PromptLevel::Warning,
                            "Remove this plugin?",
                            Some(&detail),
                            &["Remove", "Cancel"],
                            cx,
                        );
                        let folder = folder.clone();
                        cx.spawn(async move |this, cx| {
                            if answer.await != Ok(0) {
                                return;
                            }
                            let removed = cx.update(|cx| remove(&folder, cx)).await;
                            this.update(cx, |this, cx| this.act(removed.map(drop), cx))
                                .ok();
                        })
                        .detach();
                    }),
                )
            };
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(div().w(rems(8.)).child(Label::new(folder)))
                    .child(div().flex_1().child(Label::new(state)))
                    .child(toggle)
                    .child(remove_button),
            );
        }
        dialog::frame("PluginsAdmin", "Plugins Admin", cx)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::cancel))
            .child(list)
            .child(
                Button::new(
                    "available",
                    "Available (online): off, nothing reaches the network",
                )
                .disabled(true),
            )
            .children(dialog::error(self.error.as_ref()))
    }
}

#[cfg(test)]
pub(crate) mod tests;
