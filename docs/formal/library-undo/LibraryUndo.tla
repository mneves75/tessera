----------------------------- MODULE LibraryUndo -----------------------------
(***************************************************************************)
(* The Agents Notes library's undo stack (`crates/agentnotes/src/library.rs`*)
(* `UndoStack`, `Library::undo_last`, `Library::perform`) and the vault    *)
(* lock its file undos take (`notes_core::NoteMove::begin`,                *)
(* `crates/notes_core/src/meta.rs`), which refuses with `MetaError::Busy`  *)
(* while another holder (a snapshot, an import, the CLI) has it.           *)
(*                                                                         *)
(* Two notes are renamed once each, in either order; each rename pushes    *)
(* its undo. An undo runs off the main thread: it starts, then ends either *)
(* moved back or refused as Busy. Another holder takes and releases the    *)
(* lock at any time, and a rename may happen while an undo runs.           *)
(*                                                                         *)
(* Mode:                                                                   *)
(*   "fixed"     the step stays on the stack, reserved, while its undo     *)
(*               runs; it leaves on success and stays on a refusal; no     *)
(*               second undo starts meanwhile.                             *)
(*   "asShipped" v0.8.0: `undo_last` pops the step before dispatching it,  *)
(*               and a Busy refusal does not push it back (Residual 26).   *)
(*   "pushOnTop" rejected fix: pop, and push back on top after a refusal.  *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANT Mode

Notes == {1, 2}

VARIABLES
  place,         \* [Notes -> {"orig", "renamed"}]: where each note is
  renamedAt,     \* [Notes -> 0..2]: the clock tick of its rename, 0 before it
  clock,         \* ticks once per rename
  stack,         \* Seq(Notes): the undo steps, oldest first
  running,       \* 0, or the note whose undo is in flight
  heldElsewhere  \* another holder has the vault's lock

vars == <<place, renamedAt, clock, stack, running, heldElsewhere>>

Range(s) == {s[i] : i \in 1..Len(s)}

\* The sequence without its entry at index i.
Without(s, i) == SubSeq(s, 1, i - 1) \o SubSeq(s, i + 1, Len(s))

TypeOK ==
  /\ place \in [Notes -> {"orig", "renamed"}]
  /\ renamedAt \in [Notes -> 0..2]
  /\ clock \in 0..2
  /\ Len(stack) <= 2
  /\ Range(stack) \subseteq Notes
  /\ running \in {0} \cup Notes
  /\ heldElsewhere \in BOOLEAN

Init ==
  /\ place = [n \in Notes |-> "orig"]
  /\ renamedAt = [n \in Notes |-> 0]
  /\ clock = 0
  /\ stack = <<>>
  /\ running = 0
  /\ heldElsewhere = FALSE

-----------------------------------------------------------------------------
(* Library::confirm_rename -> ops::rename under the lock; take_in pushes    *)
(* Step::File(Undo::Renamed). A rename refused as Busy changes nothing.     *)
Rename(n) ==
  /\ renamedAt[n] = 0
  /\ ~heldElsewhere
  /\ place' = [place EXCEPT ![n] = "renamed"]
  /\ clock' = clock + 1
  /\ renamedAt' = [renamedAt EXCEPT ![n] = clock + 1]
  /\ stack' = Append(stack, n)
  /\ UNCHANGED <<running, heldElsewhere>>

(* A snapshot, an import or the CLI takes or lets go of VaultLock.          *)
TakeLock ==
  /\ ~heldElsewhere
  /\ heldElsewhere' = TRUE
  /\ UNCHANGED <<place, renamedAt, clock, stack, running>>

ReleaseLock ==
  /\ heldElsewhere
  /\ heldElsewhere' = FALSE
  /\ UNCHANGED <<place, renamedAt, clock, stack, running>>

(* Library::undo_last on the newest Step::File, then perform's background   *)
(* ops::undo.                                                               *)
UndoStart ==
  /\ running = 0
  /\ Len(stack) > 0
  /\ running' = stack[Len(stack)]
  /\ stack' = IF Mode = "fixed" THEN stack ELSE SubSeq(stack, 1, Len(stack) - 1)
  /\ UNCHANGED <<place, renamedAt, clock, heldElsewhere>>

\* Where the running step sits on the stack (fixed mode keeps it there).
RunIx == CHOOSE i \in 1..Len(stack) : stack[i] = running

(* ops::undo moved the note back: perform settles the step as done.         *)
UndoMoved ==
  /\ running # 0
  /\ ~heldElsewhere
  /\ place' = [place EXCEPT ![running] = "orig"]
  /\ stack' = IF Mode = "fixed" THEN Without(stack, RunIx) ELSE stack
  /\ running' = 0
  /\ UNCHANGED <<renamedAt, clock, heldElsewhere>>

(* NoteMove::begin found the lock held: MetaError::Busy, nothing moved.     *)
UndoBusy ==
  /\ running # 0
  /\ heldElsewhere
  /\ stack' = IF Mode = "pushOnTop" THEN Append(stack, running) ELSE stack
  /\ running' = 0
  /\ UNCHANGED <<place, renamedAt, clock, heldElsewhere>>

Next ==
  \/ \E n \in Notes : Rename(n)
  \/ TakeLock
  \/ ReleaseLock
  \/ UndoStart
  \/ UndoMoved
  \/ UndoBusy

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* A note still renamed, whose undo is not in flight, can be undone: its    *)
(* step is on the stack. Residual 26 breaks this after one Busy refusal.    *)
UndoNeverLost ==
  \A n \in Notes : (place[n] = "renamed" /\ running # n) => n \in Range(stack)

(* Desfazer undoes the newest operation first: the stack keeps the order    *)
(* the renames happened in, through a refusal.                              *)
NewestOnTop ==
  \A i, j \in 1..Len(stack) : i < j => renamedAt[stack[i]] < renamedAt[stack[j]]

(* A step is never offered twice, and only for a note that is renamed.      *)
StepsAreLive ==
  /\ \A i, j \in 1..Len(stack) : i # j => stack[i] # stack[j]
  /\ \A n \in Range(stack) : place[n] = "renamed"
==============================================================================
