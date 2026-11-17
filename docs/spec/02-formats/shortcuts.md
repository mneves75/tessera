# 02 — `shortcuts.xml` (M5)

Owner of the format in Notepad++ v8.9.9: `NppParameters` in `Parameters.cpp` (readers
`feedShortcut` … `feedScintKeys`, 4042–4302; writer `writeShortcuts`, 5016–5104) with pugixml's
flags in `NppXml.h:63-86`. Sources at tag `v8.9.9`, paths under `PowerEditor/src/`. Every rule is
unverified until its fixture exists ([14-conformance.md](../14-conformance.md)). The command side
(what a shortcut does, Ctrl→⌘, conflicts) is [06-commands.md](../06-commands.md); macros and Run
commands are [09-macros-run-tools.md](../09-macros-run-tools.md).

## Location and first run (SHORT-LOC-1)

`<settings>/shortcuts.xml`. When it does not exist, Notepad++ copies `shortcuts.model.xml` from its
own folder, or writes `SHORTCUT_XML_CONTENT` (`MISC/Common/NppConstants.h:408-459`) when the model
is missing too (`Parameters.cpp:1678-1688`). Tessera ships no model file and writes
`SHORTCUT_XML_CONTENT` byte for byte (CRLF line ends, tabs), so a fresh Tessera folder holds the
same bytes a fresh Notepad++ folder does. The file's HMAC is computed right after that write and
stored as trusted (SHORT-TRUST-1).

## Schema (as v8.9.9 writes it)

```xml
<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
    <InternalCommands>
        <Shortcut id="41001" Ctrl="yes" Alt="no" Shift="no" Key="78" />
        <Shortcut id="42002" Ctrl="no" Alt="no" Shift="yes" Key="45" nth="1" />
    </InternalCommands>
    <Macros>
        <Macro name="Trim Trailing Space and Save" Ctrl="no" Alt="yes" Shift="yes" Key="83" FolderName="func">
            <Action type="2" message="0" wParam="42024" lParam="0" sParam="" />
        </Macro>
    </Macros>
    <UserDefinedCommands>
        <Command name="Get PHP help" Ctrl="no" Alt="yes" Shift="no" Key="112">https://www.php.net/$(CURRENT_WORD)</Command>
    </UserDefinedCommands>
    <PluginCommands>
        <PluginCommand moduleName="NppExport.dll" internalID="2" Ctrl="yes" Alt="no" Shift="no" Key="69" />
    </PluginCommands>
    <ScintillaKeys>
        <ScintKey ScintID="2180" menuCmdID="0" Ctrl="no" Alt="no" Shift="no" Key="46">
            <NextKey Ctrl="no" Alt="no" Shift="yes" Key="46" />
        </ScintKey>
    </ScintillaKeys>
</NotepadPlus>
```

`Key` is a Windows virtual-key code (0–255; 0 = no key), the modifiers are `yes`/`no`. Attribute
order is the writer's (`insertCmd` 4721, `insertMacro` 4736, `insertUserCmd` 4765,
`insertPluginCmd` 4784, `insertScintKey` 4798). Note that `insertUserCmd` writes `FolderName`
*after* the command text, so it lands last among the attributes (4776-4780).

## Parsing (SHORT-PARSE-1)

- Load flags `parse_cdata | parse_escapes | parse_comments | parse_declaration`, without
  `parse_eol` (`NppXml.h:63-65`): comments and text keep their CR LF as written. Tessera's reader
  keeps the same: comments survive, line ends inside them are not rewritten on load.
- The root is the first `NotepadPlus` element; a file without one gives no shortcuts, macros or
  commands (`Parameters.cpp:2910-2977`), and Tessera then runs on the defaults.
- A file that pugixml cannot parse leaves every list at its defaults (`Parameters.cpp:1713-1719`).
  Tessera does the same, keeps the file untouched, and refuses to write it back until the user
  replaces it, so a broken hand edit is never overwritten.
- Booleans: `yes` is true, `no` is false, anything else or a missing attribute is the default,
  false (`getBoolAttribute`, `Parameters.cpp:719-730`).
- Integers: pugixml's `as_int` (`NppXml.h:185-187`, `pugixml/pugixml.cpp:4624-4709`): a missing
  attribute gives the stated default; otherwise leading spaces and a sign are skipped, `0x` reads
  hex, digits are read up to the first other character, a value with no digits is 0, and an
  overflow clamps to the `int` range. So `Key="abc"` is key 0 (no key, the element still applies)
  and `Key="78x"` is 78. `Key` is then truncated to a
  byte (`static_cast<unsigned char>`, `Parameters.cpp:4323`, `4347`).
- Huge input: Tessera refuses a `shortcuts.xml` larger than 16 MiB and any macro longer than
  100 000 steps before building the tree (Notepad++ has no limit; a refusal is reported, the file is
  kept as it is). Fixture SHORT-F-HUGE.

## InternalCommands (SHORT-CMD-1)

`feedShortcut` (`Parameters.cpp:4042-4069`) with `getInternalCommandShortcuts` (4297-4325):

1. A `Shortcut` with `id` ≤ 0 or missing is skipped.
2. `Key` missing → the element is skipped (the default stays).
3. The element replaces the *first* default row with that command id, except when `nth="1"`: then
   only the row whose `nth` is 1 (the second default for that command; SHORT-DEF-1) matches.
4. An id that has no default row is ignored, so a shortcut for a command Notepad++ does not list in
   `winKeyDefs` cannot be added through the file.
5. Each matched row joins the "customized" list in file order (`addUserModifiedIndex`), which is the
   order the writer uses.

The writer writes only customized rows (`writeShortcuts`, 5033-5044), with `nth` only when it is
not 0 (4731-4732). Tessera keeps unknown ids it read and writes them back after the known ones
(deviation: Notepad++ drops them on its next write).

## Macros (SHORT-MACRO-1)

`feedMacros` (4071-4092), `getActions` (4094-4173):

- A `Macro` without `Key` is skipped whole (`getShortcuts`, 4327-4348). `name` defaults to empty;
  `FolderName` puts it in a Macro submenu.
- Macros get command ids `ID_MACRO + n` (20000 + position; `resource.h:433`) in file order.
- `Action@type` defaults to 4; a type above 3 is dropped (4100-4102). `message`, `wParam`,
  `lParam` default to 0, `sParam` to empty.
- EOL normalization on load (4104-4166): an `SCI_REPLACESEL` (2170) step whose `sParam` is exactly
  `\r`, `\r\n` or `\n` becomes `SCI_NEWLINE` (2329); a `\r` step followed by `\r\n` or `\n`
  collapses to one newline. Tessera reproduces this on load and writes the normalized steps, as
  Notepad++ does.
- The writer writes every macro, its steps with all five attributes (4736-4763).

## UserDefinedCommands (SHORT-RUN-1)

`feedUserCmds` (4175-4201): a `Command` without `Key`, or with no child at all, is skipped.
Otherwise the value of its first child node, whatever its kind, is the command line
(09-macros-run-tools.md, RUN-EXEC-1): `NppXml::firstChild` and `getValue` (`NppXml.h:144-161`)
do not ask for text. The file loads with `parse_cdata | parse_escapes | parse_comments |
parse_declaration` (`NppXml.h:63-64`), so a leading comment's text becomes the command, a CDATA
section's text does, and a leading child element gives an empty command; whitespace-only text is
dropped (no `parse_ws_pcdata`) and line endings are kept (no `parse_eol`). Ids are
`ID_USER_CMD + n` (21000 + position; `resource.h:445`).

## PluginCommands (SHORT-PLUGIN-1)

`feedPluginCustomizedCmds` (4203-4234) keeps only entries whose `moduleName` and `internalID` match
a loaded plugin; the writer writes only those (5071-5077). Tessera loads no Windows plugin, so it
keeps every `PluginCommand` element inertly, in order, and writes them back unchanged (deviation,
needed for the round trip; plan ticket 4 `plugin_commands_survive`).

## ScintillaKeys (SHORT-SCI-1)

`feedScintKeys` (4236-4294): a `ScintKey` needs `ScintID` and `menuCmdID` (both default -1 →
skipped) matching one default Scintilla command (SHORT-DEF-2). Its own key replaces the first
combo after the extra combos are cleared; each `NextKey` with all four attributes present adds a
combo (an exact duplicate is not added, `shortcut.cpp:395-414`). The writer writes the main combo
and each further one as `NextKey` (4798-4828).

## Writing (SHORT-WRITE-1)

- Notepad++ writes only when a shortcut changed (`_isAnyShortcutModified`, 5018). It keeps the
  loaded tree, deletes and re-creates the five sections in place, then saves (5025-5090). Comments
  and unknown elements outside the five sections survive; comments inside them are lost, as in
  Notepad++.
- Save flags `format_indent | format_save_file_text | format_control_chars_in_hexadecimal` with a
  four-space indent, after every comment's line ends are normalized to LF
  (`saveFileShortcut`, `NppXml.h:67-86`). `format_save_file_text` writes CR LF on Windows; Tessera
  writes CR LF too, so the bytes match Notepad++'s.
- **Byte-exact round trip.** A file Tessera loads and does not change is never rewritten. When a
  change is written, the result equals what Notepad++ would write from the same tree. Fixture
  SHORT-F-RT (the shipped file) and SHORT-F-RT2 (a file saved by Notepad++ after a Shortcut Mapper
  edit).
- Every write goes through `safe_save` (ENC-SAVE-1) and recomputes the HMAC right after
  (SHORT-TRUST-1).

## Trust (SHORT-TRUST-1)

Notepad++ keeps an HMAC-SHA256 of the file's bytes, keyed by the Windows `MachineGuid`, in
`config.xml` as `<GUIConfig name="shortcutsXmlHMAC" value="…"/>` (lowercase hex;
`MISC/hmac/hmac.h:11-58`, read `Parameters.cpp:6937-6944`, written 8189-8196). It is computed:
on first-run creation (1689-1699), at every start for the file on disk (1700-1710), after every
write (5092-5103), and on Run > Validate shortcuts.xml (`NppCommands.cpp:2958-2971`). Running a
macro or a Run command first compares the two values (`NppCommands.cpp:4330-4375`,
`NppBigSwitch.cpp:1683-1730`); on a mismatch or a missing value the file opens read-only with a
warning and nothing runs.

Tessera: the same flow, with a 32-byte key generated on first use and kept in the login Keychain
([ADR 0019](../../adr/0019-run-processes-and-keychain-key.md)). A Windows HMAC cannot be checked,
so a `config.xml` imported from Windows leaves macros and Run commands blocked until the user
validates the file ([windows-mapping.md](../windows-mapping.md)). The HMAC is over the bytes that
were parsed, read once, so the file cannot change between check and use.

## Defaults (SHORT-DEF-1, SHORT-DEF-2)

- SHORT-DEF-1: `winKeyDefs` (`Parameters.cpp:103-515`, 369 rows, 119 with a key). Rows for the same
  command are consecutive; the second gets `nth` 1 (`initMenuKeys`, 2979-2988): Cut, Copy and Paste
  each have two keys (139-146).
- SHORT-DEF-2: `scintKeyDefs` (`Parameters.cpp:535-646`, 100 rows). Consecutive rows with the same
  Scintilla message are one command with several combos (`initScintillaKeys`, 2990-3013).
- Both are generated into `crates/npp_core/src/shortcut_table.rs` by `tools/gen_shortcuts.py`.
