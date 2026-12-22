# Security policy

## Reporting a vulnerability

Report a suspected vulnerability privately through GitHub's private vulnerability reporting:
the **Report a vulnerability** button on this repository's **Security** tab. Do not open a public
issue.

Include the Tessera version (About Tessera), the macOS version, the steps or the file that
reproduces it, and what you observed.

## Supported versions

Only the latest release gets security fixes.

## Scope

- In scope: Tessera's own code, the crates `crates/tessera` (the app), `crates/npp_core`,
  `crates/safe_save` (the save writer and the settings door), `crates/pi_rpc`,
  `crates/plugin_rpc`, `crates/tessera_cli`, `crates/shortcuts_text`,
  `crates/tessera_ios_core` (`ios/TesseraIOS`), `crates/agentnotes_ios_core`
  (`ios/AgentNotesIOS`), Agents Notes (`crates/agentnotes`) and the crates
  it shares with Tessera (`crates/agent_panel`, `crates/run_workspace`, `crates/notes_core` and
  `crates/tessera_features`), the example plugins in `examples/plugins/`, the scripts in
  `tools/`, and `build.sh`, `init.sh`, `crates/agentnotes/bundle.sh`, and `ios/build_ios.sh`.
- Third-party code is reported upstream, and Tessera ships a fix by moving the pin or the vendored
  copy: Zed's crates at tag `v1.33.0` as git dependencies, ten of them vendored with patches
  under `vendor/zed/` ([docs/spec/portability-ledger.csv](docs/spec/portability-ledger.csv));
  Notepad++'s Lexilla 5.5.5 (`crates/lexilla/upstream`), its Boost regex code
  (`crates/npp_regex/upstream`) and its uchardet (`crates/uchardet/upstream`), with the Scintilla
  headers and source file they need. Each is pinned by a `SHA256SUMS` file. The portability
  ledger records the lexer bounds corrections and the uchardet state-type correction.
  pi is a separate program the user installs. Advisories against the locked crates have a
  verdict each in [docs/security/dependency-advisories.md](docs/security/dependency-advisories.md).
- The threat model is in [docs/spec/01-architecture.md](docs/spec/01-architecture.md), "Threat
  model". In scope (T1 to T4): the bytes of any file the user opens and the links in it, a plugin,
  another local user who is not an admin, and the model's output. Out of scope (O1 to O3): any
  process running as the same user, an admin, root, the kernel or physical access, and the user
  acting on purpose. A finding that needs one of those is recorded as residual, not fixed.
- Known limits are not new findings unless you show a way past them: the save writer's, under
  VIEW-EXT-1 "Limits" in `docs/spec/03-editing.md`, and the residual risks recorded in
  [ADR 0018](docs/adr/0018-vendored-project-save-identity.md),
  [ADR 0020](docs/adr/0020-out-of-process-plugins.md) ("Residual risks") and
  [ADR 0021](docs/adr/0021-agent-cli-and-agent-mode.md) ("Accepted after Codex's final M9 pass"),
  and the ACP agents' and Agents Notes' boundaries and residuals in
  [docs/SECURITY.md](docs/SECURITY.md).
- Data at rest and in transit: [docs/security/data-at-rest.md](docs/security/data-at-rest.md).
- Only the latest release (`1.0.0-beta.12`) receives security fixes.

## Disclosure

Fixes are released first; the report is then credited in the changelog unless you ask otherwise.
