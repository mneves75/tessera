---- MODULE AppPosition ----
(***************************************************************************)
(* AppPosition follow-and-flush (VIEW-POS-1): app_position.rs record       *)
(* (:142-204) on every workspace window's bounds change and activation,    *)
(* the SAVE_DEBOUNCE flush task (:30, :186-193), flush_to_preferences      *)
(* (:282-296) and the quit write (before_quit :300-312, then               *)
(* preferences::save, preferences.rs:189-195).                             *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  Windows,    \* workspace windows
  Frames,     \* normal frames a window can be moved to
  MaxMoves,   \* moves, zooms and unzooms in all
  KeepTask,   \* an unchanged record keeps the pending flush (:194-195), TRUE in the code
  Fix,        \* recommended fix: a zoomed window's normal frame is its own last one
  OpenZoomed  \* config.xml says isMaximized: the first window opens zoomed

None == [f |-> "none", z |-> FALSE]   \* no record yet
Screen == "screen"   \* a zoomed window's own frame (gpui_macos window.rs:965-973 reports Windowed)

VARIABLES
  normal,     \* each window's normal (unzoomed) frame
  zoomed,     \* NSWindow isZoomed (Window::is_maximized)
  lastOwn,    \* the fix's state: each window's own last normal frame
  moves,
  pos,        \* Placement.position: [f, z] or None
  owner,      \* the window that recorded pos (the front window)
  task,       \* Placement.save_task: "none" | "pending"
  prefs,      \* Preferences.config's AppPosition (in memory)
  disk,       \* config.xml's AppPosition
  quit

vars == <<normal, zoomed, lastOwn, moves, pos, owner, task, prefs, disk, quit>>

Rec(f, z) == [f |-> f, z |-> z]

(* Window 1 is the first window, opened at config.xml's AppPosition (its  *)
(* normal frame) and zoomed when isMaximized (:134-139); observe_new       *)
(* records it at once (:49-50) with no previous record (Placement::default *)
(* at :47, never seeded from config.xml). The other windows record when    *)
(* first activated.                                                        *)
Init ==
  /\ normal \in [Windows -> Frames]
  /\ zoomed = [w \in Windows |-> w = 1 /\ OpenZoomed]
  /\ lastOwn = normal
  /\ moves = 0 /\ owner = 1 /\ task = "pending"
  /\ pos = IF OpenZoomed THEN Rec(IF Fix THEN normal[1] ELSE Screen, TRUE) ELSE Rec(normal[1], FALSE)
  /\ prefs = Rec(normal[1], OpenZoomed) /\ disk = prefs /\ quit = FALSE

(* record(window): the new position from the window's bounds (:151-172);  *)
(* changed -> a new debounce task replaces the old one (:180-193);         *)
(* unchanged -> the pending one is kept (:194-195).                        *)
Record(w, nNormal, nZoomed) ==
  LET new == IF nZoomed[w]
               THEN Rec(IF Fix THEN lastOwn[w] ELSE IF pos = None THEN Screen ELSE pos.f, TRUE)
               ELSE Rec(nNormal[w], FALSE)
  IN /\ pos' = new
     /\ owner' = w
     /\ task' = IF pos # new THEN "pending" ELSE IF KeepTask THEN task ELSE "none"
     /\ lastOwn' = IF nZoomed[w] THEN lastOwn ELSE [lastOwn EXCEPT ![w] = nNormal[w]]

Move(w, f) ==
  /\ ~quit /\ moves < MaxMoves /\ owner = w /\ ~zoomed[w] /\ normal[w] # f
  /\ normal' = [normal EXCEPT ![w] = f]
  /\ moves' = moves + 1
  /\ Record(w, normal', zoomed)
  /\ UNCHANGED <<zoomed, prefs, disk, quit>>

ToggleZoom(w) ==
  /\ ~quit /\ moves < MaxMoves /\ owner = w   \* the zoom acts on the active (key) window
  /\ zoomed' = [zoomed EXCEPT ![w] = ~@]
  /\ moves' = moves + 1
  /\ Record(w, normal, zoomed')
  /\ UNCHANGED <<normal, prefs, disk, quit>>

(* observe_window_activation records the window that became active.       *)
Activate(w) ==
  /\ ~quit /\ owner # w
  /\ Record(w, normal, zoomed)
  /\ UNCHANGED <<normal, zoomed, moves, prefs, disk, quit>>

(* The debounce timer fires: flush, and save when the value changed.       *)
Flush ==
  /\ ~quit /\ task = "pending"
  /\ task' = "none"
  /\ IF pos # None /\ prefs # pos THEN prefs' = pos /\ disk' = pos ELSE UNCHANGED <<prefs, disk>>
  /\ UNCHANGED <<normal, zoomed, lastOwn, moves, pos, owner, quit>>

(* on_app_quit: before_quit drops the task and flushes; save writes.      *)
Quit ==
  /\ ~quit /\ quit' = TRUE
  /\ task' = "none"
  /\ prefs' = IF pos # None THEN pos ELSE prefs
  /\ disk' = prefs'
  /\ UNCHANGED <<normal, zoomed, lastOwn, moves, pos, owner>>

Next ==
  \/ Flush \/ Quit
  \/ \E w \in Windows : ToggleZoom(w) \/ Activate(w) \/ \E f \in Frames : Move(w, f)

Spec == Init /\ [][Next]_vars /\ WF_vars(Flush)

TypeOK == task \in {"none", "pending"} /\ moves \in 0..MaxMoves

(* Nothing to flush is ever forgotten: with no task pending, the file     *)
(* holds the last record (so a crash 500 ms after the last move loses     *)
(* nothing).                                                               *)
NoLostRecord == (pos # None /\ task = "none") => disk = pos
(* The quit write holds the front window's placement.                     *)
QuitWritesFront == quit => disk = pos
(* A pending flush happens.                                                *)
FlushHappens == (task = "pending") ~> (task = "none")
(* A zoomed window's saved frame is its own normal frame (rcNormalPosition).*)
ZoomKeepsOwnNormal == (pos # None /\ pos.z) => pos.f = normal[owner]
====
