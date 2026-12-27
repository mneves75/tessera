---- MODULE RegistryCache ----
(***************************************************************************)
(* Conditional HTTP ETag / Last-Modified registry cache in                 *)
(* crates/agent_panel/src/install.rs (`fetch_registry_cached`).            *)
(* Proves 304 Not Modified never succeeds on an empty or corrupt cache and *)
(* conditional validators never cross redirect hops to another URL.        *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  Reject304WithoutCache,     \* TRUE: refuse 304 when no valid cached entry was sent
  DropValidatorsOnRedirect   \* TRUE: redirect hops build fresh request without If-None-Match

CacheStates == {"empty", "v1", "v2", "corrupt"}
ServerStates == {"v1", "v2"}
Phases == {"idle", "sending", "redirected", "done"}
Results == {"none", "v1", "v2", "corrupt", "empty", "error"}

VARIABLES
  cache,              \* "empty" | "v1" | "v2" | "corrupt"
  server,             \* "v1" | "v2"
  phase,              \* "idle" | "sending" | "redirected" | "done"
  sentValidator,      \* "none" | "v1" | "v2"
  forwardedValidator, \* "none" | "v1" | "v2"
  result,             \* Results
  stale304Accept,     \* witness: 304 accepted without valid matching cache
  leakedValidator     \* witness: conditional header forwarded across redirect hop

vars == <<cache, server, phase, sentValidator, forwardedValidator, result, stale304Accept, leakedValidator>>

Init ==
  /\ cache \in {"empty", "v1", "corrupt"}
  /\ server = "v1"
  /\ phase = "idle"
  /\ sentValidator = "none"
  /\ forwardedValidator = "none"
  /\ result = "none"
  /\ stale304Accept = FALSE
  /\ leakedValidator = FALSE

ServerUpdate ==
  /\ server = "v1"
  /\ server' = "v2"
  /\ UNCHANGED <<cache, phase, sentValidator, forwardedValidator, result, stale304Accept, leakedValidator>>

BeginFetch ==
  /\ phase = "idle"
  /\ phase' = "sending"
  /\ sentValidator' = IF cache \in {"v1", "v2"} THEN cache ELSE "none"
  /\ forwardedValidator' = IF cache \in {"v1", "v2"} THEN cache ELSE "none"
  /\ result' = "none"
  /\ UNCHANGED <<cache, server, stale304Accept, leakedValidator>>

RedirectHop ==
  /\ phase = "sending"
  /\ phase' = "redirected"
  /\ IF DropValidatorsOnRedirect
     THEN /\ forwardedValidator' = "none"
          /\ UNCHANGED leakedValidator
     ELSE /\ IF sentValidator /= "none"
             THEN leakedValidator' = TRUE
             ELSE UNCHANGED leakedValidator
          /\ UNCHANGED forwardedValidator
  /\ UNCHANGED <<cache, server, sentValidator, result, stale304Accept>>

Receive200 ==
  /\ phase \in {"sending", "redirected"}
  /\ phase' = "done"
  /\ cache' = server
  /\ result' = server
  /\ UNCHANGED <<server, sentValidator, forwardedValidator, stale304Accept, leakedValidator>>

Receive304 ==
  /\ phase \in {"sending", "redirected"}
  /\ phase' = "done"
  /\ IF Reject304WithoutCache
     THEN IF sentValidator \in {"v1", "v2"} /\ forwardedValidator = sentValidator /\ cache = sentValidator
          THEN /\ result' = cache
               /\ UNCHANGED stale304Accept
          ELSE /\ result' = "error"
               /\ UNCHANGED stale304Accept
     ELSE /\ result' = cache
          /\ IF cache \notin {"v1", "v2"} \/ forwardedValidator /= sentValidator
             THEN stale304Accept' = TRUE
             ELSE UNCHANGED stale304Accept
  /\ UNCHANGED <<cache, server, sentValidator, forwardedValidator, leakedValidator>>

Next ==
  \/ ServerUpdate
  \/ BeginFetch
  \/ RedirectHop
  \/ Receive200
  \/ Receive304

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ cache \in CacheStates
  /\ server \in ServerStates
  /\ phase \in Phases
  /\ sentValidator \in {"none", "v1", "v2"}
  /\ forwardedValidator \in {"none", "v1", "v2"}
  /\ result \in Results
  /\ stale304Accept \in BOOLEAN
  /\ leakedValidator \in BOOLEAN

ValidResultOnSuccess == result \notin {"empty", "corrupt"}
No304WithoutValidCache == ~stale304Accept
NoValidatorLeakAcrossRedirect == ~leakedValidator
====
