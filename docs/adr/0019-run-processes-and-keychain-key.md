# ADR 0019 — Run commands as child processes, and the `shortcuts.xml` key in the Keychain

Status: accepted, 2026-11-20, as implemented in `commands/run.rs` and `user_shortcuts.rs`;
proposed 2026-11-16 (M5 plan, Decisions › Run and Trust). Numbered 0019 because 0014–0018 are
taken or reserved on other branches.

## Context

Notepad++ runs a Run command with `ShellExecute(…, "open", …)`
(`WinControls/StaticDialog/RunDlg/RunDlg.cpp:238`): one call that opens a URL in the browser, a
document in its application, or starts a program, after splicing `$(VARIABLE)` values into the
command text (`expandNppEnvironmentStrs`, 124-200). It guards saved macros and Run commands with an
HMAC-SHA256 of `shortcuts.xml` keyed by the Windows `MachineGuid` (`MISC/hmac/hmac.h:11-58`,
`NppCommands.cpp:4330-4375`). macOS has neither `ShellExecute` nor a machine GUID meant as a
secret, and splicing a file name into shell text is an injection on a Unix shell.

## Decision

**Child processes.** A Run command is split as `extractArgs` does (`RunDlg.cpp:46`) and then:

- a URL (`scheme:` …) or an existing document path is opened with `NSWorkspace`, never executed;
  the launch classification selects the URL or file API and only file paths are looked up.
  (Revised 2026-11-28: only a path with a `/` is looked up; a bare program name always runs from
  `PATH`, and a path classified as a document is opened only once `links::checked_file_target`
  (CFG-DEV-8) accepts it, so a file in the document's folder named like a program, or an
  application bundle, is never opened in its place; security audit run 2,
  `bare-program-classified-against-document-folder`.)
- anything else runs with no shell: `$(NAME)` and `%NAME%` are expanded as text in Notepad++'s
  order, the program is started directly, and the arguments are its argv, split by the Microsoft
  C runtime's rules a Windows program applies to what `ShellExecute` hands it. No shell parses
  anything, so a value can move argument boundaries, as in Notepad++, but cannot execute;
  `PATH` is the login shell's, captured as ADR 0012 does for pi, and the working folder is the
  active document's folder, else the home folder. (Revised 2026-11-16: the first design ran
  `/bin/zsh -f -c` with values in the environment, and `$(( ))` arithmetic subscripts executed
  a value; Codex review m5d.)
- the child inherits only stdin (`/dev/null`) and pipes for stdout and stderr. Tessera drains the
  pipes and logs their byte counts and the child's exit status. Quitting Tessera leaves the
  child running, as with `ShellExecute`;
- Windows-only programs (`cmd`, `powershell`, `*.exe`, `*.bat`) are reported and not run.

Every launch goes through one `Host` trait so tests inject a recorder. The Run tests that check
argv start only a dumper script they write to a temporary folder, through the real process
builder; no test starts Terminal or any other program.

**Keychain key.** Tessera's HMAC key is 32 random bytes from the system's secure generator, created
on first use and stored as one Keychain item, an internet password, through GPUI's credential API
(`cx.write_credentials`, `gpui/src/app.rs:2168`), named for Tessera and its settings folder, so two
settings folders (`-settingsDir`) have two keys. The HMAC itself is computed as Notepad++ computes
it (HMAC-SHA256, lowercase hex, `npp_core`'s `hmac` over the `sha2` crate) and stored where
Notepad++ stores it, `config.xml` `shortcutsXmlHMAC`, so `config.xml` keeps its layout. Reading the key never prompts at
launch: it is read on the first write or Validate, or the first saved macro or Run command of a
signed file. The shipped `shortcuts.xml` is trusted without a signature, so its commands run
without the key. For any other file a missing or unreadable key counts as untrusted (the user
validates again), never as trusted, and a write or Validate that could not sign says so. Tests never
touch the login Keychain: GPUI's test platform stores nothing.

## Alternatives rejected

- **Textual expansion into `/bin/sh -c`**, as Notepad++ splices text: injection through a file name
  or `CURRENT_WORD`.
- **`open` for everything**: cannot run a script or pass arguments to a program.
- **Key derived from the hardware UUID** (`IOPlatformUUID`): not secret, readable by any process, so
  any program could forge a valid HMAC; Notepad++'s `MachineGuid` has the same weakness.
- **HMAC in Zed's SQLite database**: `config.xml` would no longer carry the value Notepad++ reads, and
  an imported folder would lose it.

## Consequences

- Two new local side effects, added to the list in ADR 0011: a Run command starts a process when the
  user chooses it, and signing `shortcuts.xml`, or checking a signed one, creates or reads one
  Keychain item.
- A `config.xml` copied from Windows carries an HMAC Tessera cannot verify: its macros and Run
  commands stay blocked until the user validates `shortcuts.xml` (windows-mapping.md).
- Under App Sandbox (ADR 0010) a Run command could not start arbitrary programs; Tessera is not
  sandboxed today, and this ADR is revisited if that changes.
