#!/usr/bin/env python3
"""Generate crates/npp_core/src/shortcut_table.rs from Notepad++ v8.9.9.

Sources, read from the upstream reference clone (default .scratch/upstream/npp):
- PowerEditor/src/Parameters.cpp: winKeyDefs (the default shortcuts) and scintKeyDefs (the
  Scintilla default keys), kept in source order: the second row of a command gets nth 1
  (initMenuKeys) and consecutive Scintilla rows of one message merge (initScintillaKeys).
- PowerEditor/src/NppCommands.cpp: the switch under `if (_recordingMacro)`; a case group is
  recordable when its body pushes recordedMacroStep(id).
- PowerEditor/src/MISC/Common/NppConstants.h: SHORTCUT_XML_CONTENT, the shipped shortcuts.xml,
  byte for byte, and the keys of its macros and Run commands.
- scintilla/src/Editor.cxx: NotifyMacroRecord, the messages Scintilla reports while recording
  (its case labels up to the `break;`).
- PowerEditor/src/WinControls/shortcut/shortcut.cpp: recordedMacroStep::isMacroable, the
  messages playback accepts with text (type 1) and with numbers (type 0).
- Values: menuCmdID.h and resource.h (IDM_*, IDC_*), scintilla/include/Scintilla.h (SCI_*),
  keys.h (VK_0-9, VK_A-Z) and, for the other VK_* names, which come from Windows' winuser.h and
  are not in the clone, Microsoft's Virtual-Key Codes table embedded below.

usage: tools/gen_shortcuts.py [--check] [--npp DIR]
  --check  exit 1 when the checked-in file differs from what would be generated.
"""
import argparse
import importlib.util
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates/npp_core/src/shortcut_table.rs"
TAG = "v8.9.9"
DEFAULT_ROWS = 369
RECORDABLE_IDS = 194
MACRO_RECORDED = 111
MACROABLE = (6, 104)

# learn.microsoft.com/windows/win32/inputdev/virtual-key-codes (winuser.h values).
WINUSER_VK = {
    "VK_BACK": 0x08, "VK_TAB": 0x09, "VK_RETURN": 0x0D, "VK_ESCAPE": 0x1B, "VK_SPACE": 0x20,
    "VK_PRIOR": 0x21, "VK_NEXT": 0x22, "VK_END": 0x23, "VK_HOME": 0x24, "VK_LEFT": 0x25,
    "VK_UP": 0x26, "VK_RIGHT": 0x27, "VK_DOWN": 0x28, "VK_INSERT": 0x2D, "VK_DELETE": 0x2E,
    **{f"VK_NUMPAD{n}": 0x60 + n for n in range(10)},
    "VK_MULTIPLY": 0x6A, "VK_ADD": 0x6B, "VK_SEPARATOR": 0x6C, "VK_SUBTRACT": 0x6D,
    "VK_DECIMAL": 0x6E, "VK_DIVIDE": 0x6F,
    **{f"VK_F{n}": 0x6F + n for n in range(1, 25)},
    "VK_OEM_1": 0xBA, "VK_OEM_PLUS": 0xBB, "VK_OEM_COMMA": 0xBC, "VK_OEM_MINUS": 0xBD,
    "VK_OEM_PERIOD": 0xBE, "VK_OEM_2": 0xBF, "VK_OEM_3": 0xC0, "VK_OEM_4": 0xDB,
    "VK_OEM_5": 0xDC, "VK_OEM_6": 0xDD, "VK_OEM_7": 0xDE, "VK_OEM_8": 0xDF, "VK_OEM_102": 0xE2,
}


def load_parse_defines():
    # python3 -I keeps tools/ off sys.path, so gen_menu.py is loaded by path.
    spec = importlib.util.spec_from_file_location("gen_menu", ROOT / "tools/gen_menu.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.parse_defines


def resolver(*evaluators):
    def value(name):
        for evaluate in evaluators:
            try:
                return evaluate(name)
            except KeyError:
                continue
        raise SystemExit(f"gen_shortcuts: no value for {name}")

    return value


def vk_values(src, parse_defines):
    keys_h = parse_defines(src / "keys.h")

    def value(name):
        if name.isdigit():
            return int(name)
        if name in WINUSER_VK:
            return WINUSER_VK[name]
        try:
            return keys_h(name)
        except KeyError:
            raise SystemExit(f"gen_shortcuts: unknown virtual key {name}")

    return value


def array_rows(text, name):
    """The uncommented `{ … }` rows of `static constexpr <type> name[] { … };`, in order."""
    lines = text.splitlines()
    start = next(i for i, line in enumerate(lines) if re.search(rf"\b{name}\[\]", line))
    rows = []
    for number, line in enumerate(lines[start + 1 :], start + 2):
        stripped = line.strip()
        if stripped == "};":
            return rows
        if stripped in ("", "{") or stripped.startswith("//"):
            continue
        body = re.fullmatch(r"\{(.*)\},?\s*(//.*)?", stripped)
        if not body:
            raise SystemExit(f"gen_shortcuts: unexpected row at {name}, line {number}: {stripped!r}")
        rows.append((number, [field.strip() for field in body.group(1).split(",")]))
    raise SystemExit(f"gen_shortcuts: {name} has no end")


def flag(text):
    if text not in ("true", "false"):
        raise SystemExit(f"gen_shortcuts: expected true or false, got {text!r}")
    return text == "true"


def wide_string(text):
    if text == "nullptr":
        return None
    match = re.fullmatch(r'L"((?:[^"\\]|\\.)*)"', text)
    if not match:
        raise SystemExit(f"gen_shortcuts: expected a wide string, got {text!r}")
    return match.group(1)


def default_shortcuts(parameters, command_value, vk):
    out = []
    previous = None
    for _, (key, command, ctrl, alt, shift, name) in array_rows(parameters, "winKeyDefs"):
        out.append(
            {
                "command": command,
                "value": command_value(command),
                "combo": (flag(ctrl), flag(alt), flag(shift), vk(key), key),
                "nth": 1 if command == previous else 0,
                "name": wide_string(name),
            }
        )
        previous = command
    if len(out) != DEFAULT_ROWS:
        raise SystemExit(f"gen_shortcuts: winKeyDefs has {len(out)} rows, expected {DEFAULT_ROWS}")
    return out


def scintilla_commands(parameters, sci_value, command_value, vk):
    out = []
    for _, (name, message, ctrl, alt, shift, key, redirect) in array_rows(parameters, "scintKeyDefs"):
        combo = (flag(ctrl), flag(alt), flag(shift), vk(key), key)
        message_value = sci_value(message)
        if out and out[-1]["message"] == message_value:
            # ScintillaKeyMap::addKeyCombo (shortcut.cpp:395-414).
            keys = out[-1]["keys"]
            if combo[3] == 0:
                continue
            if keys[0][3] == 0:
                keys[0] = combo
            elif all(existing[:4] != combo[:4] for existing in keys):
                keys.append(combo)
            continue
        out.append(
            {
                "name": wide_string(name),
                "message": message_value,
                "menu": 0 if redirect == "0" else command_value(redirect),
                "keys": [combo],
            }
        )
    return out


def recordable_commands(commands_cpp):
    lines = commands_cpp.splitlines()
    start = next(
        i
        for i in range(len(lines) - 1)
        if lines[i].strip() == "if (_recordingMacro)" and lines[i + 1].strip() == "switch (id)"
    )
    groups = []
    labels, body = [], []
    for line in lines[start + 2 :]:
        if line.startswith("}"):  # the end of Notepad_plus::command
            break
        case = re.fullmatch(r"\s*case\s+(\w+)\s*:\s*", line)
        if case:
            if body:
                groups.append((labels, body))
                labels, body = [], []
            labels.append(case.group(1))
        elif labels and line.strip():
            body.append(line)
    if labels:
        groups.append((labels, body))
    ids = [label for labels, body in groups if any("recordedMacroStep(id)" in line for line in body) for label in labels]
    if len(ids) != RECORDABLE_IDS:
        raise SystemExit(f"gen_shortcuts: {len(ids)} recordable ids, expected {RECORDABLE_IDS}")
    return ids


def macro_recorded(editor_cxx, sci_value):
    """The messages Editor::NotifyMacroRecord passes on: its case labels up to the `break;`.
    The labels after it (NewLine) fall through to `default`, which filters them out."""
    lines = editor_cxx.splitlines()
    start = next(i for i, line in enumerate(lines) if line.startswith("void Editor::NotifyMacroRecord("))
    names = []
    for line in lines[start:]:
        if line.strip() == "break;":
            break
        case = re.fullmatch(r"\s*case Message::(\w+):\s*", line)
        if case:
            names.append("SCI_" + case.group(1).upper())
    if len(names) != MACRO_RECORDED:
        raise SystemExit(f"gen_shortcuts: {len(names)} recorded messages, expected {MACRO_RECORDED}")
    return start + 1, [(name, sci_value(name)) for name in names]


def macroable(shortcut_cpp, sci_value):
    """recordedMacroStep::isMacroable: the case group that needs mtUseSParameter, then the one
    that needs mtUseLParameter."""
    lines = shortcut_cpp.splitlines()
    start = next(i for i, line in enumerate(lines) if line.startswith("bool recordedMacroStep::isMacroable()"))
    groups, current = [], []
    for line in lines[start:]:
        case = re.match(r"\s*case (SCI_\w+)\s*:", line)
        if case:
            current.append(case.group(1))
        elif "mtUseSParameter" in line or "mtUseLParameter" in line:
            groups.append(("text" if "mtUseSParameter" in line else "numeric", current))
            current = []
        elif line.strip().startswith("default:"):
            break
    kinds = dict(groups)
    if list(kinds) != ["text", "numeric"] or (len(kinds["text"]), len(kinds["numeric"])) != MACROABLE:
        raise SystemExit(f"gen_shortcuts: isMacroable groups {[(k, len(v)) for k, v in groups]}, expected {MACROABLE}")
    return start + 1, {kind: [(name, sci_value(name)) for name in names] for kind, names in kinds.items()}


C_ESCAPES = {"r": "\r", "n": "\n", "t": "\t", '"': '"', "\\": "\\"}


def shipped_file(constants):
    """SHORTCUT_XML_CONTENT's bytes, one source line per entry: each line ends with a `\\`
    continuation, and its escapes are C's."""
    match = re.search(r'SHORTCUT_XML_CONTENT\[\] = "\\\n(.*?)\n";', constants, re.S)
    if not match:
        raise SystemExit("gen_shortcuts: SHORTCUT_XML_CONTENT not found")
    lines = []
    for line in match.group(1).splitlines():
        if not line.endswith("\\"):
            raise SystemExit(f"gen_shortcuts: SHORTCUT_XML_CONTENT line without continuation: {line!r}")
        lines.append(re.sub(r"\\(.)", lambda m: C_ESCAPES[m.group(1)], line[:-1]))
    return lines


def rust_escaped(text):
    return '"' + "".join({"\\": "\\\\", '"': '\\"', "\r": "\\r", "\n": "\\n", "\t": "\\t"}.get(c, c) for c in text) + '"'


def shipped_file_shortcuts(constants):
    match = re.search(r'SHORTCUT_XML_CONTENT\[\] = "\\\n(.*?)\n";', constants, re.S)
    if not match:
        raise SystemExit("gen_shortcuts: SHORTCUT_XML_CONTENT not found")
    xml = "".join(line.removesuffix("\\r\\n\\") for line in match.group(1).splitlines())
    xml = re.sub(r"<!--.*?-->", "", xml.replace('\\"', '"'), flags=re.S)
    out = []
    for element in re.finditer(r"<(Macro|Command) ([^>]*)>", xml):
        attributes = dict(re.findall(r'(\w+)="([^"]*)"', element.group(2)))
        kind = "Macro" if element.group(1) == "Macro" else "RunCommand"
        combo = tuple(attributes[name] == "yes" for name in ("Ctrl", "Alt", "Shift"))
        out.append((kind, attributes["name"], (*combo, int(attributes["Key"]), None)))
    return out


def rust_string(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def rust_combo(combo):
    ctrl, alt, shift, key, name = combo
    note = f" /* {name} */" if name and name.startswith("VK_") and name != "VK_NULL" else ""
    return (
        f"KeyCombo {{ ctrl: {str(ctrl).lower()}, alt: {str(alt).lower()}, "
        f"shift: {str(shift).lower()}, key: 0x{key:02X}{note} }}"
    )


def generate(npp):
    src = npp / "PowerEditor/src"
    parse_defines = load_parse_defines()
    command_value = resolver(parse_defines(src / "menuCmdID.h"), parse_defines(src / "resource.h"))
    sci_value = resolver(parse_defines(npp / "scintilla/include/Scintilla.h"))
    vk = vk_values(src, parse_defines)
    parameters = (src / "Parameters.cpp").read_text(encoding="utf-8", errors="replace")

    defaults = default_shortcuts(parameters, command_value, vk)
    scintilla = scintilla_commands(parameters, sci_value, command_value, vk)
    recordable = recordable_commands((src / "NppCommands.cpp").read_text(encoding="utf-8", errors="replace"))
    constants = (src / "MISC/Common/NppConstants.h").read_text(encoding="utf-8", errors="replace")
    shipped = shipped_file_shortcuts(constants)
    shipped_lines = shipped_file(constants)
    recorded_line, recorded = macro_recorded(
        (npp / "scintilla/src/Editor.cxx").read_text(encoding="utf-8", errors="replace"), sci_value
    )
    macroable_line, playable = macroable(
        (src / "WinControls/shortcut/shortcut.cpp").read_text(encoding="utf-8", errors="replace"), sci_value
    )

    out = [
        f"// @generated by tools/gen_shortcuts.py from Notepad++ {TAG}: PowerEditor/src/Parameters.cpp",
        "// (winKeyDefs, scintKeyDefs), NppCommands.cpp (the macro-recording switch), NppConstants.h",
        "// (SHORTCUT_XML_CONTENT), WinControls/shortcut/shortcut.cpp (isMacroable), menuCmdID.h,",
        "// resource.h, keys.h, scintilla/src/Editor.cxx (NotifyMacroRecord) and",
        "// scintilla/include/Scintilla.h. Do not edit; run tools/gen_shortcuts.py.",
        "",
        "use crate::macros::SciMessage;",
        "use crate::menu::CommandId;",
        "use crate::shortcuts::{DefaultShortcut, KeyCombo, ScintillaCommand, ShippedKind, ShippedShortcut};",
        "",
        f"/// `winKeyDefs` (Parameters.cpp:103): {len(defaults)} rows in source order.",
        "pub static DEFAULT_SHORTCUTS: &[DefaultShortcut] = &[",
    ]
    for row in defaults:
        name = f"Some({rust_string(row['name'])})" if row["name"] is not None else "None"
        out.append(
            f"    DefaultShortcut {{ command: CommandId {{ name: {rust_string(row['command'])}, value: {row['value']} }}, "
            f"key: {rust_combo(row['combo'])}, nth: {row['nth']}, name: {name} }},"
        )
    out += [
        "];",
        "",
        f"/// `scintKeyDefs` (Parameters.cpp:535): {len(scintilla)} commands, consecutive rows merged.",
        "pub static SCINTILLA_COMMANDS: &[ScintillaCommand] = &[",
    ]
    for command in scintilla:
        keys = ", ".join(rust_combo(combo) for combo in command["keys"])
        out.append(
            f"    ScintillaCommand {{ name: {rust_string(command['name'])}, message: {command['message']}, "
            f"menu_command: {command['menu']}, keys: &[{keys}] }},"
        )
    out += [
        "];",
        "",
        f"/// The {len(recordable)} command ids Notepad_plus::command records into a macro (NppCommands.cpp:4418).",
        "pub static RECORDABLE_COMMANDS: &[CommandId] = &[",
    ]
    for name in recordable:
        out.append(f"    CommandId {{ name: {rust_string(name)}, value: {command_value(name)} }},")
    out += [
        "];",
        "",
        "/// The macros and Run commands of the shipped shortcuts.xml (NppConstants.h:408), with their keys.",
        "pub static SHIPPED_FILE_SHORTCUTS: &[ShippedShortcut] = &[",
    ]
    for kind, name, combo in shipped:
        out.append(f"    ShippedShortcut {{ kind: ShippedKind::{kind}, name: {rust_string(name)}, key: {rust_combo(combo)} }},")
    out.append("];")
    out += [
        "",
        "/// The shipped shortcuts.xml, SHORTCUT_XML_CONTENT (NppConstants.h:408), byte for byte.",
        "pub static SHIPPED_FILE: &str = concat!(",
    ]
    out.extend(f"    {rust_escaped(line)}," for line in shipped_lines)
    out.append(");")

    def messages(doc, name, rows):
        out.extend(["", doc, f"pub static {name}: &[SciMessage] = &["])
        out.extend(f"    SciMessage {{ name: {rust_string(n)}, value: {v} }}," for n, v in rows)
        out.append("];")

    messages(
        f"/// The {len(recorded)} messages Scintilla reports while recording (scintilla/src/Editor.cxx:{recorded_line}).",
        "MACRO_RECORDED",
        recorded,
    )
    messages(
        f"/// isMacroable's messages that play with text, type 1 (WinControls/shortcut/shortcut.cpp:{macroable_line}).",
        "MACROABLE_TEXT",
        playable["text"],
    )
    messages(
        f"/// isMacroable's messages that play with numbers, type 0 (WinControls/shortcut/shortcut.cpp:{macroable_line}).",
        "MACROABLE_NUMERIC",
        playable["numeric"],
    )
    out.append("")
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--npp", type=pathlib.Path, default=ROOT / ".scratch/upstream/npp")
    args = parser.parse_args()
    text = generate(args.npp)
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != text:
            print(f"gen_shortcuts: {OUTPUT.relative_to(ROOT)} is stale; run tools/gen_shortcuts.py", file=sys.stderr)
            return 1
        return 0
    OUTPUT.write_text(text, encoding="utf-8")
    print(f"gen_shortcuts: wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
