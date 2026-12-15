//! Macro steps, the recording rules and the playback verdict (docs/spec/09-macros-run-tools.md,
//! MACRO-STEP-1 and MACRO-REC-1). Notepad++ facts only: how a step maps to a Zed action lives in
//! the app.

pub use crate::shortcut_table::{MACRO_RECORDED, MACROABLE_NUMERIC, MACROABLE_TEXT};
use crate::shortcuts::RECORDABLE_COMMANDS;

pub mod model;

/// A Scintilla message by its `Scintilla.h` name and value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SciMessage {
    pub name: &'static str,
    pub value: u32,
}

pub const SCI_ADDTEXT: u32 = 2001;
pub const SCI_REPLACESEL: u32 = 2170;
pub const SCI_NEWLINE: u32 = 2329;

/// `IDM_EDIT_INSERT_DATETIME_SHORT`, `_LONG` and `_CUSTOMIZED` (`menuCmdID.h`).
const INSERT_DATETIME: [u32; 3] = [42084, 42085, 42086];

/// One `recordedMacroStep` (`WinControls/shortcut/shortcut.h:283-303`), by its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Type 0, `mtUseLParameter`: a Scintilla message with numeric parameters.
    Message {
        message: u32,
        wparam: u64,
        lparam: u64,
    },
    /// Type 1, `mtUseSParameter`: a Scintilla message with text.
    Text {
        message: u32,
        wparam: u64,
        text: String,
    },
    /// Type 2, `mtMenuCommand`: a Notepad++ command id.
    Command(u32),
    /// Type 3, `mtSavedSnR`: a saved Find/Replace action, kept as read.
    SavedSearch {
        message: u32,
        wparam: u64,
        lparam: u64,
        text: String,
    },
}

/// Appends a step Scintilla reported (`SCN_MACRORECORD`, `NppNotification.cpp:527-565`). A
/// one-character `SCI_REPLACESEL` of `\n` or `\r` becomes `SCI_NEWLINE`, which plays with the
/// document's own line ending. In a Windows-EOL document the `\n` of a CR LF pair replaces the
/// `SCI_NEWLINE` its `\r` made, so one Enter is one step.
pub fn record_message(steps: &mut Vec<Step>, step: Step, windows_eol: bool) {
    if let Step::Text {
        message: SCI_REPLACESEL,
        text,
        ..
    } = &step
        && (text == "\n" || text == "\r")
    {
        if windows_eol
            && text == "\n"
            && matches!(
                steps.last(),
                Some(Step::Message {
                    message: SCI_NEWLINE,
                    ..
                })
            )
        {
            steps.pop();
        }
        steps.push(Step::Message {
            message: SCI_NEWLINE,
            wparam: 0,
            lparam: 0,
        });
        return;
    }
    steps.push(step);
}

/// Appends a command after it performs (`NppCommands.cpp:4418-4644`); false, recording nothing,
/// when the command is not recordable. Insert Date Time first removes the `SCI_REPLACESEL` and
/// `SCI_ADDTEXT` its insertion recorded, when they are the last two steps (4626-4641).
pub fn record_command(steps: &mut Vec<Step>, id: u32) -> bool {
    if !RECORDABLE_COMMANDS
        .iter()
        .any(|command| command.value == id)
    {
        return false;
    }
    if INSERT_DATETIME.contains(&id)
        && let [
            ..,
            Step::Text {
                message: SCI_REPLACESEL,
                ..
            },
            Step::Text {
                message: SCI_ADDTEXT,
                ..
            },
        ] = steps.as_slice()
    {
        steps.truncate(steps.len() - 2);
    }
    steps.push(Step::Command(id));
    true
}

/// The Scintilla messages a command leaves in the macro when Notepad++ does not record the
/// command itself (`NppCommands.cpp:4615-4621`), with the editor focused and
/// `lineCopyCutWithoutSelection` at its default, on (`Parameters.h:964`): Cut and Copy without a
/// selection take the line (495-529), Paste is `SCI_PASTE` (639-660), and Move Line Up/Down are
/// `SCI_MOVESELECTEDLINESUP/DOWN` (2149-2155, `ScintillaEditView.cpp:3674-3685`). Empty for any
/// other command.
pub fn command_messages(name: &str, has_selection: bool) -> Vec<Step> {
    let names: &[&str] = match (name, has_selection) {
        ("IDM_EDIT_CUT", true) => &["SCI_CUT"],
        ("IDM_EDIT_CUT", false) => &["SCI_COPYALLOWLINE", "SCI_LINEDELETE"],
        ("IDM_EDIT_COPY", true) => &["SCI_COPY"],
        ("IDM_EDIT_COPY", false) => &["SCI_COPYALLOWLINE"],
        ("IDM_EDIT_PASTE", _) => &["SCI_PASTE"],
        ("IDM_EDIT_LINE_UP", _) => &["SCI_MOVESELECTEDLINESUP"],
        ("IDM_EDIT_LINE_DOWN", _) => &["SCI_MOVESELECTEDLINESDOWN"],
        _ => &[],
    };
    names
        .iter()
        .map(|name| Step::Message {
            message: value(name).expect("a recorded message"),
            wparam: 0,
            lparam: 0,
        })
        .collect()
}

/// The value of a message Scintilla records or `isMacroable` accepts.
pub fn value(name: &str) -> Option<u32> {
    MACRO_RECORDED
        .iter()
        .chain(MACROABLE_NUMERIC)
        .chain(MACROABLE_TEXT)
        .find(|message| message.name == name)
        .map(|message| message.value)
}

/// How faithfully Tessera can play a macroable message, from the sources (docs/specs/m5-commands/
/// macros.md, the SCI↔Zed table). The text names the known difference or the missing piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fidelity {
    Exact,
    Approx(&'static str),
    None(&'static str),
}

const GEOMETRY: &str = "Scintilla's view geometry (pixel goal x, display lines, folds or rectangle virtual space) is unavailable to the text model; a following delete could change different text";
const COLUMNS: &str = "Scintilla's pixel x is Tessera's display column, tabs to their stop and East Asian wide characters as two, where Scintilla measures the font; refused while word wrap is on or lines are folded";
const PAGE: &str = "the page is the view's whole rows less one, as Scintilla's, with x the display column; the scroll position is not modelled; refused while word wrap is on or lines are folded";

/// The wrap forms of Home and End, each the plain form on a view without wrap
/// (`S/Editor.cxx:3594-3632`: the display line is the document line).
pub const UNWRAPPED: &[(&str, &str)] = &[
    ("SCI_HOMEWRAP", "SCI_HOME"),
    ("SCI_HOMEWRAPEXTEND", "SCI_HOMEEXTEND"),
    ("SCI_VCHOMEWRAP", "SCI_VCHOME"),
    ("SCI_VCHOMEWRAPEXTEND", "SCI_VCHOMEEXTEND"),
    ("SCI_LINEENDWRAP", "SCI_LINEEND"),
    ("SCI_LINEENDWRAPEXTEND", "SCI_LINEENDEXTEND"),
];

/// Whether `name` plays only on a view with neither word wrap nor folds.
pub fn needs_unwrapped_view(name: &str) -> bool {
    model::VERTICAL.contains(&name) || UNWRAPPED.iter().any(|(wrap, _)| *wrap == name)
}

const SEARCH: &str = "regular expressions: Boost's flavor against Zed's";

/// The fidelity of a message `isMacroable` accepts, or `None` for any other message.
pub fn fidelity(name: &str) -> Option<Fidelity> {
    use Fidelity::*;
    Some(match name {
        "SCI_REPLACESEL" => {
            Approx("Zed's bracket rule wraps a selection in the pair; Scintilla replaces it")
        }
        "SCI_ADDTEXT" | "SCI_INSERTTEXT" | "SCI_APPENDTEXT" | "SCI_FORMFEED" | "SCI_CLEARALL"
        | "SCI_GOTOLINE" | "SCI_GOTOPOS" | "SCI_NEWLINE" => Exact,
        "SCI_SELECTALL" => Exact,
        "SCI_HOME" | "SCI_HOMEEXTEND" | "SCI_LINEEND" | "SCI_LINEENDEXTEND"
        | "SCI_DOCUMENTSTART" | "SCI_DOCUMENTEND" => Exact,
        "SCI_DOCUMENTSTARTEXTEND" | "SCI_DOCUMENTENDEXTEND" => None(
            "Scintilla document extension can keep overlapping selections and rebuild rectangles; Zed cannot represent that selection state",
        ),
        "SCI_DELETEBACK" | "SCI_CLEAR" | "SCI_DELETEBACKNOTLINE" | "SCI_LINEDELETE" => Exact,
        "SCI_LINEDUPLICATE"
        | "SCI_SELECTIONDUPLICATE"
        | "SCI_MOVESELECTEDLINESUP"
        | "SCI_MOVESELECTEDLINESDOWN"
        | "SCI_LINETRANSPOSE" => Exact,
        "SCI_CUT" | "SCI_COPY" | "SCI_PASTE" | "SCI_COPYALLOWLINE" | "SCI_LINECUT"
        | "SCI_LINECOPY" => Exact,
        "SCI_SCROLLTOSTART"
        | "SCI_SCROLLTOEND"
        | "SCI_LINESCROLLUP"
        | "SCI_LINESCROLLDOWN"
        | "SCI_VERTICALCENTRECARET" => Exact,
        // Cosmetic, and only from a macro file: Scintilla never records them.
        "SCI_SETCARETLINEBACKALPHA" | "SCI_SETVIRTUALSPACEOPTIONS" => Exact,
        "SCI_CHARLEFT" | "SCI_CHARLEFTEXTEND" | "SCI_CHARRIGHT" | "SCI_CHARRIGHTEXTEND" => Exact,
        "SCI_LINEUP" | "SCI_LINEUPEXTEND" | "SCI_LINEDOWN" | "SCI_LINEDOWNEXTEND" => {
            Approx(COLUMNS)
        }
        "SCI_PARAUP" | "SCI_PARAUPEXTEND" | "SCI_PARADOWN" | "SCI_PARADOWNEXTEND" => None(GEOMETRY),
        // The same toggle between the first non-blank and the line start in both.
        "SCI_VCHOME" | "SCI_VCHOMEEXTEND" => Exact,
        "SCI_HOMEDISPLAY"
        | "SCI_HOMEDISPLAYEXTEND"
        | "SCI_LINEENDDISPLAY"
        | "SCI_LINEENDDISPLAYEXTEND"
        | "SCI_VCHOMEDISPLAY"
        | "SCI_VCHOMEDISPLAYEXTEND" => None(GEOMETRY),
        // Their plain forms on an unwrapped view, and refused on a wrapped one (`UNWRAPPED`).
        "SCI_HOMEWRAP"
        | "SCI_HOMEWRAPEXTEND"
        | "SCI_LINEENDWRAP"
        | "SCI_LINEENDWRAPEXTEND"
        | "SCI_VCHOMEWRAP"
        | "SCI_VCHOMEWRAPEXTEND" => Exact,
        "SCI_WORDLEFT"
        | "SCI_WORDLEFTEXTEND"
        | "SCI_WORDRIGHT"
        | "SCI_WORDRIGHTEXTEND"
        | "SCI_WORDLEFTEND"
        | "SCI_WORDLEFTENDEXTEND"
        | "SCI_WORDRIGHTEND"
        | "SCI_WORDRIGHTENDEXTEND" => Exact,
        "SCI_WORDPARTLEFT"
        | "SCI_WORDPARTLEFTEXTEND"
        | "SCI_WORDPARTRIGHT"
        | "SCI_WORDPARTRIGHTEXTEND" => Exact,
        "SCI_PAGEUP" | "SCI_PAGEUPEXTEND" | "SCI_PAGEDOWN" | "SCI_PAGEDOWNEXTEND" => Approx(PAGE),
        "SCI_STUTTEREDPAGEUP"
        | "SCI_STUTTEREDPAGEUPEXTEND"
        | "SCI_STUTTEREDPAGEDOWN"
        | "SCI_STUTTEREDPAGEDOWNEXTEND" => None(GEOMETRY),
        "SCI_SETSELECTIONMODE"
        | "SCI_LINEUPRECTEXTEND"
        | "SCI_LINEDOWNRECTEXTEND"
        | "SCI_CHARLEFTRECTEXTEND"
        | "SCI_CHARRIGHTRECTEXTEND"
        | "SCI_HOMERECTEXTEND"
        | "SCI_VCHOMERECTEXTEND"
        | "SCI_LINEENDRECTEXTEND"
        | "SCI_PAGEUPRECTEXTEND"
        | "SCI_PAGEDOWNRECTEXTEND" => None(GEOMETRY),
        "SCI_TAB" | "SCI_BACKTAB" => Exact,
        "SCI_UPPERCASE" | "SCI_LOWERCASE" => {
            Approx("Unicode case rules against Scintilla's per-encoding mapping")
        }
        "SCI_SEARCHANCHOR" | "SCI_SEARCHNEXT" | "SCI_SEARCHPREV" => Approx(SEARCH),
        "SCI_CANCEL" => Exact,
        "SCI_EDITTOGGLEOVERTYPE" => None("Zed has no overtype mode"),
        "SCI_DELLINELEFT" | "SCI_DELLINERIGHT" => Exact,
        // Performed with Scintilla's own rules (`char_class::next_word_*`); the classes are the
        // UTF-8 ones, and Notepad++'s custom word characters (config.xml) are not read yet.
        "SCI_DELWORDLEFT" | "SCI_DELWORDRIGHT" | "SCI_DELWORDRIGHTEND" => Approx(
            "Scintilla's UTF-8 classes in every document, without Notepad++'s custom word \
             characters",
        ),
        _ => return Option::None,
    })
}

/// What playback does with one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// A command, or a macroable message with its fidelity.
    Play(Fidelity),
    /// Not macroable: Notepad++ skips it (`shortcut.cpp:1069-1070`), and so does Tessera.
    Skip,
    /// Tessera refuses the whole macro, naming the reason (MACRO-STEP-1's deviation).
    Refuse(&'static str),
}

/// The verdict for `step`: a type-0 or type-1 message plays when `isMacroable` accepts it with
/// that type (`shortcut.cpp:925-1057`), unless Tessera has no counterpart for it.
pub fn verdict(step: &Step) -> Verdict {
    let (message, table) = match step {
        Step::Command(_) => return Verdict::Play(Fidelity::Exact),
        Step::SavedSearch { .. } => {
            return Verdict::Refuse("Find/Replace steps wait on the Find dialog (M3)");
        }
        Step::Message { message, .. } => (*message, MACROABLE_NUMERIC),
        Step::Text { message, .. } => (*message, MACROABLE_TEXT),
    };
    let Some(found) = table.iter().find(|m| m.value == message) else {
        return Verdict::Skip;
    };
    match fidelity(found.name) {
        Some(Fidelity::None(reason)) => Verdict::Refuse(reason),
        Some(fidelity) => Verdict::Play(fidelity),
        Option::None => unreachable!("every macroable message has a fidelity row"),
    }
}

/// A step as `shortcuts.xml` holds it (`getActions`, `Parameters.cpp:4094-4173`): the type picks
/// which fields count. A type-2 step's command is its `wParam` (`shortcut.cpp:1062-1065`).
pub fn from_file(step: &crate::formats::shortcuts::MacroStep) -> Step {
    let message = step.message as u32;
    match step.kind {
        0 => Step::Message {
            message,
            wparam: step.wparam,
            lparam: step.lparam,
        },
        1 => Step::Text {
            message,
            wparam: step.wparam,
            text: step.sparam.clone(),
        },
        2 => Step::Command(step.wparam as u32),
        _ => Step::SavedSearch {
            message,
            wparam: step.wparam,
            lparam: step.lparam,
            text: step.sparam.clone(),
        },
    }
}

/// `step` as `insertMacro` writes it (`Parameters.cpp:4736-4763`), every field spelled out; a
/// text step's `lParam` and a command's `message` are 0, as `recordedMacroStep` sets them
/// (`shortcut.h:289-297`).
pub fn to_file(step: &Step) -> crate::formats::shortcuts::MacroStep {
    use crate::formats::shortcuts::MacroStep;
    match step {
        Step::Message {
            message,
            wparam,
            lparam,
        } => MacroStep {
            kind: 0,
            message: *message as i32,
            wparam: *wparam,
            lparam: *lparam,
            sparam: String::new(),
        },
        Step::Text {
            message,
            wparam,
            text,
        } => MacroStep {
            kind: 1,
            message: *message as i32,
            wparam: *wparam,
            lparam: 0,
            sparam: text.clone(),
        },
        Step::Command(id) => MacroStep {
            kind: 2,
            message: 0,
            wparam: u64::from(*id),
            lparam: 0,
            sparam: String::new(),
        },
        Step::SavedSearch {
            message,
            wparam,
            lparam,
            text,
        } => MacroStep {
            kind: 3,
            message: *message as i32,
            wparam: *wparam,
            lparam: *lparam,
            sparam: text.clone(),
        },
    }
}

/// Run a Macro Multiple Times' "Run until the end of file" (MACRO-MULTI-1,
/// `NppBigSwitch.cpp:1769-1799`): the state kept between runs, with Notepad++'s names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntilEof {
    counter: usize,
    last_line: isize,
    curr_line: isize,
    delta_last_line: isize,
    delta_curr_line: isize,
    cursor_moved_up: bool,
}

impl UntilEof {
    /// Before the first run: the last line's index and the caret's line (1749-1750).
    pub fn new(line_count: usize, caret_line: usize) -> Self {
        Self {
            counter: 0,
            last_line: line_count as isize - 1,
            curr_line: caret_line as isize,
            delta_last_line: 0,
            delta_curr_line: 0,
            cursor_moved_up: false,
        }
    }

    /// After a run, with the document's line count and the caret's line then: whether to run
    /// again. The steps in Notepad++'s order, the first check on the deltas of the run before.
    pub fn again(&mut self, line_count: usize, caret_line: usize) -> bool {
        self.counter += 1;
        if self.counter > 2
            && self.cursor_moved_up != (self.delta_curr_line < 0)
            && self.delta_last_line >= 0
        {
            return false;
        }
        self.cursor_moved_up = self.delta_curr_line < 0;
        self.delta_last_line = line_count as isize - 1 - self.last_line;
        self.delta_curr_line = caret_line as isize - self.curr_line;
        if self.delta_curr_line == 0 && self.delta_last_line >= 0 {
            return false;
        }
        if self.delta_last_line < self.delta_curr_line {
            self.last_line += self.delta_last_line;
        }
        self.curr_line += self.delta_curr_line;
        !(self.curr_line > self.last_line
            || self.curr_line < 0
            || (self.delta_curr_line == 0
                && self.curr_line == 0
                && (self.delta_last_line >= 0 || self.cursor_moved_up)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn names(table: &[SciMessage]) -> BTreeSet<&'static str> {
        table.iter().map(|m| m.name).collect()
    }

    fn text(message: u32, text: &str) -> Step {
        Step::Text {
            message,
            wparam: 0,
            text: text.into(),
        }
    }

    fn newline() -> Step {
        Step::Message {
            message: SCI_NEWLINE,
            wparam: 0,
            lparam: 0,
        }
    }

    fn record(input: &[Step], windows_eol: bool) -> Vec<Step> {
        let mut steps = Vec::new();
        for step in input {
            record_message(&mut steps, step.clone(), windows_eol);
        }
        steps
    }

    /// Recorded but not macroable: Notepad++ keeps them and skips them at playback. Macroable
    /// but never recorded: they reach a macro only from a file, or, for SCI_NEWLINE, from the
    /// EOL rule.
    #[test]
    fn recorded_and_macroable_sets_differ_as_the_sources_do() {
        assert_eq!(
            (
                MACRO_RECORDED.len(),
                MACROABLE_TEXT.len(),
                MACROABLE_NUMERIC.len()
            ),
            (111, 6, 104)
        );
        let recorded = names(MACRO_RECORDED);
        let macroable: BTreeSet<_> = names(MACROABLE_TEXT)
            .union(&names(MACROABLE_NUMERIC))
            .copied()
            .collect();
        assert_eq!(
            recorded.difference(&macroable).copied().collect::<Vec<_>>(),
            [
                "SCI_CUTALLOWLINE",
                "SCI_LINEDEDENT",
                "SCI_LINEINDENT",
                "SCI_LINEREVERSE"
            ]
        );
        assert_eq!(
            macroable.difference(&recorded).copied().collect::<Vec<_>>(),
            [
                "SCI_NEWLINE",
                "SCI_SETCARETLINEBACKALPHA",
                "SCI_SETVIRTUALSPACEOPTIONS"
            ]
        );
        let value = |name| {
            MACROABLE_TEXT
                .iter()
                .chain(MACROABLE_NUMERIC)
                .find(|m| m.name == name)
                .expect("macroable")
                .value
        };
        assert_eq!(
            (
                value("SCI_ADDTEXT"),
                value("SCI_REPLACESEL"),
                value("SCI_NEWLINE")
            ),
            (SCI_ADDTEXT, SCI_REPLACESEL, SCI_NEWLINE)
        );
    }

    #[test]
    fn every_macroable_message_has_a_fidelity() {
        for message in MACROABLE_TEXT.iter().chain(MACROABLE_NUMERIC) {
            assert!(fidelity(message.name).is_some(), "{}", message.name);
        }
        assert_eq!(fidelity("SCI_LINEINDENT"), Option::None);
    }

    #[test]
    fn newline_steps_normalize_as_notepad() {
        let enter_crlf = [text(SCI_REPLACESEL, "\r"), text(SCI_REPLACESEL, "\n")];
        // A CR LF document: each Enter reports its two characters and records one step.
        assert_eq!(record(&enter_crlf, true), [newline()]);
        assert_eq!(
            record(&[enter_crlf.clone(), enter_crlf.clone()].concat(), true),
            [newline(), newline()]
        );
        // An LF document: two Enters are two steps, and a lone CR normalizes too.
        let lf = [text(SCI_REPLACESEL, "\n"), text(SCI_REPLACESEL, "\n")];
        assert_eq!(record(&lf, false), [newline(), newline()]);
        assert_eq!(record(&[text(SCI_REPLACESEL, "\r")], false), [newline()]);
        // The pop is for a CR LF document only.
        assert_eq!(record(&enter_crlf, false), [newline(), newline()]);
        // Only a one-character SCI_REPLACESEL normalizes.
        let kept = [
            text(SCI_REPLACESEL, "\r\n"),
            text(SCI_REPLACESEL, ""),
            text(SCI_ADDTEXT, "\n"),
            text(SCI_REPLACESEL, "a"),
        ];
        assert_eq!(record(&kept, true), kept);
    }

    #[test]
    fn datetime_drops_its_text_steps() {
        let insertion = [
            text(SCI_REPLACESEL, ""),
            text(SCI_ADDTEXT, "10:42 16/11/2026"),
        ];
        for id in INSERT_DATETIME {
            let mut steps = vec![text(SCI_REPLACESEL, "x")];
            steps.extend(insertion.clone());
            assert!(record_command(&mut steps, id));
            assert_eq!(steps, [text(SCI_REPLACESEL, "x"), Step::Command(id)]);
        }
        // Erased only as the last two steps in that order; the command is recorded either way.
        let mut one = vec![insertion[1].clone()];
        assert!(record_command(&mut one, INSERT_DATETIME[0]));
        assert_eq!(
            one,
            [insertion[1].clone(), Step::Command(INSERT_DATETIME[0])]
        );
        let mut reversed = vec![insertion[1].clone(), insertion[0].clone()];
        assert!(record_command(&mut reversed, INSERT_DATETIME[0]));
        assert_eq!(reversed.len(), 3);
        // Another command leaves the steps before it alone.
        let mut other = insertion.to_vec();
        assert!(record_command(&mut other, 42016)); // IDM_EDIT_UPPERCASE
        assert_eq!(other.len(), 3);
        // Cut is left to its Scintilla message (NppCommands.cpp:4615-4621).
        let mut cut = Vec::new();
        assert!(!record_command(&mut cut, 42001));
        assert!(cut.is_empty());
    }

    #[test]
    fn unrecorded_commands_leave_their_scintilla_messages() {
        let names = |name, selection| {
            command_messages(name, selection)
                .into_iter()
                .map(|step| match step {
                    Step::Message { message, .. } => {
                        MACRO_RECORDED
                            .iter()
                            .find(|m| m.value == message)
                            .expect("recorded")
                            .name
                    }
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(names("IDM_EDIT_CUT", true), ["SCI_CUT"]);
        assert_eq!(
            names("IDM_EDIT_CUT", false),
            ["SCI_COPYALLOWLINE", "SCI_LINEDELETE"]
        );
        assert_eq!(names("IDM_EDIT_COPY", false), ["SCI_COPYALLOWLINE"]);
        assert_eq!(names("IDM_EDIT_PASTE", false), ["SCI_PASTE"]);
        assert_eq!(
            names("IDM_EDIT_LINE_DOWN", true),
            ["SCI_MOVESELECTEDLINESDOWN"]
        );
        assert!(names("IDM_EDIT_UPPERCASE", true).is_empty());
    }

    #[test]
    fn the_verdict_follows_is_macroable() {
        assert!(matches!(
            verdict(&text(SCI_REPLACESEL, "a")),
            Verdict::Play(Fidelity::Approx(_))
        ));
        // The right message with the wrong type is not macroable (shortcut.cpp:930-935).
        let numeric_replacesel = Step::Message {
            message: SCI_REPLACESEL,
            wparam: 0,
            lparam: 0,
        };
        assert_eq!(verdict(&numeric_replacesel), Verdict::Skip);
        assert_eq!(verdict(&text(SCI_NEWLINE, "")), Verdict::Skip);
        assert_eq!(verdict(&newline()), Verdict::Play(Fidelity::Exact));
        let indent = Step::Message {
            message: 2813,
            wparam: 0,
            lparam: 0,
        }; // SCI_LINEINDENT
        assert_eq!(verdict(&indent), Verdict::Skip);
        let overtype = Step::Message {
            message: 2324,
            wparam: 0,
            lparam: 0,
        }; // SCI_EDITTOGGLEOVERTYPE
        assert_eq!(
            verdict(&overtype),
            Verdict::Refuse("Zed has no overtype mode")
        );
        let search = Step::SavedSearch {
            message: 1700,
            wparam: 0,
            lparam: 0,
            text: String::new(),
        };
        assert!(matches!(verdict(&search), Verdict::Refuse(_)));
        assert_eq!(
            verdict(&Step::Command(42016)),
            Verdict::Play(Fidelity::Exact)
        );
    }

    /// LINEUP/DOWN, PAGEUP/DOWN and their EXTENDs play on the column model, and the wrap forms of
    /// Home and End play as their plain forms; all of them only on an unwrapped view. The
    /// RECTEXTEND forms, stuttered pages, paragraphs and display-line moves stay refused.
    #[test]
    fn vertical_moves_play_on_an_unwrapped_view() {
        let play = |name: &str| {
            verdict(&Step::Message {
                message: value(name).expect(name),
                wparam: 0,
                lparam: 0,
            })
        };
        for name in model::VERTICAL {
            assert!(
                matches!(play(name), Verdict::Play(Fidelity::Approx(_))),
                "{name}"
            );
            assert!(needs_unwrapped_view(name), "{name}");
        }
        for (name, plain) in UNWRAPPED {
            assert_eq!(play(name), Verdict::Play(Fidelity::Exact), "{name}");
            assert!(model::MOVES.contains(plain), "{plain}");
            assert!(needs_unwrapped_view(name), "{name}");
        }
        for name in [
            "SCI_LINEUPRECTEXTEND",
            "SCI_PAGEDOWNRECTEXTEND",
            "SCI_STUTTEREDPAGEUP",
            "SCI_PARADOWN",
            "SCI_HOMEDISPLAY",
            "SCI_LINEENDDISPLAYEXTEND",
        ] {
            assert!(matches!(play(name), Verdict::Refuse(_)), "{name}");
        }
        assert!(!needs_unwrapped_view("SCI_LINEEND"));
    }

    /// MACRO-MULTI-1 (`NppBigSwitch.cpp:1769-1799`), driven with the line count and caret line
    /// each run leaves, as three macros would leave them.
    #[test]
    fn run_to_eof_stops_as_notepad() {
        // Each run moves the caret down a line: it stops once the caret stays on the last line.
        let mut eof = UntilEof::new(5, 0);
        let runs = 1 + (1..=4).take_while(|&line| eof.again(5, line)).count();
        assert_eq!(runs, 5);
        assert!(!eof.again(5, 4));
        // Each run deletes the caret's line, which stays 0: it stops when no line is removed.
        let mut eof = UntilEof::new(3, 0);
        assert!(eof.again(2, 0));
        assert!(eof.again(1, 0));
        assert!(!eof.again(1, 0));
        // The caret goes down, up, then down: from the third run a change of direction stops it.
        let mut eof = UntilEof::new(10, 5);
        assert!(eof.again(10, 6));
        assert!(eof.again(10, 5));
        assert!(!eof.again(10, 6));
        // Moving up to line 0 runs once more, then stops when the caret stays there.
        let mut eof = UntilEof::new(10, 1);
        assert!(eof.again(10, 0));
        assert!(!eof.again(10, 0));
    }

    /// A saved macro's steps read back as the steps that were recorded (`saved_macro_round_trips`
    /// covers the file; this, the step mapping).
    #[test]
    fn steps_map_to_file_actions_and_back() {
        let steps = [
            Step::Message {
                message: 2300,
                wparam: 0,
                lparam: u64::MAX,
            },
            Step::Text {
                message: SCI_REPLACESEL,
                wparam: 0,
                text: "é\r\n<".into(),
            },
            Step::Command(42024),
            Step::SavedSearch {
                message: 1,
                wparam: 2,
                lparam: 3,
                text: "x".into(),
            },
        ];
        for step in &steps {
            assert_eq!(from_file(&to_file(step)), *step);
        }
        assert_eq!(to_file(&Step::Command(42024)).kind, 2);
        assert_eq!(to_file(&Step::Command(42024)).wparam, 42024);
    }
}
