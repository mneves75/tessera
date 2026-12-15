--------------------------- MODULE AgentPermission ---------------------------
(***************************************************************************)
(* Permission prompt stale-click invalidation and policy enforcement       *)
(* (`crates/agent_panel/src/permission.rs`, `policy.rs`, `store.rs`).      *)
(*                                                                         *)
(* Models `AgentRun::decide` / `answer` (`store.rs`), `policy::decide` /   *)
(* `pick_option` (`policy.rs`), and `PermissionView::render` / `allow_seen`*)
(* (`permission.rs`).                                                      *)
(*                                                                         *)
(* Every action names the Rust function it stands for; `README.md` holds   *)
(* the exact `file:line` table.                                            *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
  MaxReqs,  \* maximum permission requests sent in one run
  Mut       \* "none" | "noStaleCheck" | "noPolicyDeny" | "noJudgeOnAnswer" | "allowAlways"

Kinds == {"Read", "Edit", "SwitchMode"}
Locs == {"in", "out"}
Inputs == {"v1", "v2"}
Modes == {"Perguntar", "Editar"}

NoPrompt == [id |-> 0, kind |-> "Read", locs |-> "in", input |-> "v1"]

VARIABLES
  mode,           \* "Perguntar" | "Editar"
  nextId,         \* 1..MaxReqs+1
  asking,         \* sequence of waiting request ids (`AgentRun.asking`)
  call,           \* [1..MaxReqs -> [kind, locs, input, status \in {"none", "pending", "allowed", "denied"}]]
  \* PermissionView state (`permission.rs:142-149`)
  drawn,          \* Prompt last drawn (NoPrompt = None)
  shown,          \* whether "Permitir uma vez" is enabled (`!disabled`)
  seen,           \* Prompt captured by the button closure on last render
  \* History / safety flags
  allowedDisallowed, \* SwitchMode, or Edit in Perguntar, was ever allowed
  allowedUnseen,     \* Allow ran for call params that were not drawn & unchanged
  usedAllowAlways    \* AllowAlways option was ever picked

vars == <<mode, nextId, asking, call, drawn, shown, seen,
          allowedDisallowed, allowedUnseen, usedAllowAlways>>

TypeOK ==
  /\ mode \in Modes
  /\ nextId \in 1..(MaxReqs + 1)
  /\ asking \in Seq(1..MaxReqs)
  /\ drawn \in [id : 0..MaxReqs, kind : Kinds, locs : Locs, input : Inputs]
  /\ shown \in BOOLEAN
  /\ seen \in [id : 0..MaxReqs, kind : Kinds, locs : Locs, input : Inputs]
  /\ allowedDisallowed \in BOOLEAN
  /\ allowedUnseen \in BOOLEAN
  /\ usedAllowAlways \in BOOLEAN

Decide(m, k) ==
  IF Mut = "noPolicyDeny" THEN "AskUser"
  ELSE IF k = "SwitchMode" THEN "Deny"
  ELSE IF m = "Perguntar" /\ k \in {"Edit"} THEN "Deny"
  ELSE "AskUser"

CurrentPrompt ==
  IF Len(asking) = 0 THEN NoPrompt
  ELSE LET id == asking[1]
           c == call[id]
       IN [id |-> id, kind |-> c.kind, locs |-> c.locs, input |-> c.input]

Init ==
  /\ mode \in Modes
  /\ nextId = 1
  /\ asking = <<>>
  /\ call = [i \in 1..MaxReqs |-> [kind |-> "Read", locs |-> "in", input |-> "v1", status |-> "none"]]
  /\ drawn = NoPrompt
  /\ shown = FALSE
  /\ seen = NoPrompt
  /\ allowedDisallowed = FALSE
  /\ allowedUnseen = FALSE
  /\ usedAllowAlways = FALSE

-----------------------------------------------------------------------------
(* Agent sends a tool authorization request -> AgentRun::decide (`store.rs:311-326`) *)

SendRequest(k, l, inp) ==
  /\ nextId <= MaxReqs
  /\ LET id == nextId
         dec == Decide(mode, k)
     IN
     /\ nextId' = nextId + 1
     /\ IF dec = "AskUser" THEN
          /\ call' = [call EXCEPT ![id] = [kind |-> k, locs |-> l, input |-> inp, status |-> "pending"]]
          /\ asking' = Append(asking, id)
        ELSE
          /\ call' = [call EXCEPT ![id] = [kind |-> k, locs |-> l, input |-> inp, status |-> "denied"]]
          /\ UNCHANGED asking
  /\ UNCHANGED <<mode, drawn, shown, seen, allowedDisallowed, allowedUnseen, usedAllowAlways>>

(* Agent mutates a waiting tool call before user clicks (`ToolCallUpdated`) *)
MutateWaitingCall(k, l, inp) ==
  /\ Len(asking) > 0
  /\ LET id == asking[1]
         c == call[id]
     IN
     /\ (k # c.kind \/ l # c.locs \/ inp # c.input)
     /\ call' = [call EXCEPT ![id] = [kind |-> k, locs |-> l, input |-> inp, status |-> "pending"]]
  /\ UNCHANGED <<mode, nextId, asking, drawn, shown, seen,
                 allowedDisallowed, allowedUnseen, usedAllowAlways>>

(* PermissionView::render (`permission.rs:240-372`)                        *)
Render ==
  LET p == CurrentPrompt IN
  IF p.id = 0 THEN
    /\ drawn' = NoPrompt
    /\ shown' = FALSE
    /\ seen' = NoPrompt
    /\ UNCHANGED <<mode, nextId, asking, call, allowedDisallowed, allowedUnseen, usedAllowAlways>>
  ELSE
    /\ LET wasShown == (drawn = p) IN
       /\ IF ~wasShown THEN
            /\ drawn' = p
            /\ shown' = FALSE
            /\ seen' = p
          ELSE
            /\ UNCHANGED drawn
            /\ shown' = TRUE
            /\ seen' = p
    /\ UNCHANGED <<mode, nextId, asking, call, allowedDisallowed, allowedUnseen, usedAllowAlways>>

(* Helper: AgentRun::answer (`store.rs:296-309`) + carry_out (`:347-371`)   *)
CarryOut(id, allow, clickedSeen) ==
  /\ asking' = SelectSeq(asking, LAMBDA x : x # id)
  /\ LET c == call[id]
         judgement == Decide(mode, c.kind)
         finalAllow == allow /\ (Mut = "noJudgeOnAnswer" \/ judgement # "Deny")
         cur == [id |-> id, kind |-> c.kind, locs |-> c.locs, input |-> c.input]
     IN
     IF finalAllow THEN
       /\ call' = [call EXCEPT ![id].status = "allowed"]
       /\ allowedDisallowed' = (allowedDisallowed \/ c.kind = "SwitchMode" \/ (mode = "Perguntar" /\ c.kind = "Edit"))
       /\ allowedUnseen' = (allowedUnseen \/ clickedSeen # cur)
       /\ usedAllowAlways' = (usedAllowAlways \/ Mut = "allowAlways")
     ELSE
       /\ call' = [call EXCEPT ![id].status = "denied"]
       /\ UNCHANGED <<allowedDisallowed, allowedUnseen, usedAllowAlways>>

(* User clicks "Permitir uma vez" (`permission.rs:224-230` allow_seen)     *)
ClickAllow ==
  /\ shown
  /\ seen.id # 0
  /\ \E i \in 1..Len(asking) : asking[i] = seen.id
  /\ LET p == CurrentPrompt IN
     IF Mut # "noStaleCheck" /\ (drawn # seen \/ p # seen) THEN
       \* Stale click rejected: redraws, does not answer!
       /\ shown' = FALSE
       /\ UNCHANGED <<mode, nextId, asking, call, drawn, seen,
                      allowedDisallowed, allowedUnseen, usedAllowAlways>>
     ELSE
       /\ CarryOut(seen.id, TRUE, seen)
       /\ UNCHANGED <<mode, nextId, drawn, shown, seen>>

(* Direct AgentRun::answer(id, TRUE) when testing `noJudgeOnAnswer`       *)
DirectAnswerAllow ==
  /\ Mut = "noJudgeOnAnswer"
  /\ Len(asking) > 0
  /\ LET id == asking[1]
         c == call[id]
     IN
     /\ CarryOut(id, TRUE, [id |-> id, kind |-> c.kind, locs |-> c.locs, input |-> c.input])
     /\ UNCHANGED <<mode, nextId, drawn, shown, seen>>

(* User clicks "Negar" (`permission.rs:216-220`, `:355-357`)               *)
ClickDeny ==
  /\ Len(asking) > 0
  /\ CarryOut(asking[1], FALSE, seen)
  /\ UNCHANGED <<mode, nextId, drawn, shown, seen>>

Next ==
  \/ \E k \in Kinds, l \in Locs, inp \in Inputs :
       SendRequest(k, l, inp) \/ MutateWaitingCall(k, l, inp)
  \/ Render
  \/ ClickAllow
  \/ DirectAnswerAllow
  \/ ClickDeny

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

(* SwitchMode, and Edit in Perguntar, are never allowed. *)
NoDisallowedAllowed == ~allowedDisallowed

(* "Permitir uma vez" never allows a call whose kind, locations, or input changed since drawn. *)
NoStaleOrUnseenAllow == ~allowedUnseen

(* AllowAlways is never selected (`policy::pick_option`, `policy.rs:110-122`). *)
NeverAllowAlways == ~usedAllowAlways

=============================================================================
