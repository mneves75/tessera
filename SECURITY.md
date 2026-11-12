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

- In scope: Tessera's own code (`Sources/EditorKit`, `Sources/Tessera`, the bridges in
  `Sources/NppCore` and `Sources/NppEngine`), and its build and release scripts.
- Vendored components (Scintilla, Lexilla, Boost.Regex, pugixml, uchardet, files from Notepad++)
  are kept pristine and reported upstream; Tessera ships a fix by updating the vendored copy.
- Known limits of the save writer are listed under VIEW-EXT-1 "Limits" in
  `docs/spec/03-editing.md`; they are not new findings unless you show a way past them. Two
  confirmed Medium findings are open, not accepted: a recreated file loses its ACL (G1), and a
  mode changed after the file was loaded is overwritten by the save (G2).
- Data at rest: [docs/security/data-at-rest.md](docs/security/data-at-rest.md).

## Disclosure

Fixes are released first; the report is then credited in the changelog unless you ask otherwise.
