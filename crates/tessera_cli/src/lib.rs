//! The agent CLI's protocol (ADR 0021, MAC-CLI-1): argument parsing, with Notepad++'s own
//! command-line flags where they map, and one JSON request and one JSON reply per connection over
//! a Unix socket only the same user can reach. No Zed or GPUI here: the app links this crate for
//! the server side, and `tessera-cli` for the client side.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use npp_core::command_line::{notepad_style, unquoted, unquoted_ends};
use serde::{Deserialize, Serialize};

/// The socket's file name in the per-user temp folder.
pub const SOCKET_NAME: &str = "tessera-cli.sock";
/// Names another socket path; tests use a temporary folder.
pub const SOCKET_ENV: &str = "TESSERA_CLI_SOCKET";

/// One request; the app answers each with one [`Reply`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Opens `paths` (absolute). With `wait`, the reply comes once every one of them is closed.
    Open {
        paths: Vec<PathBuf>,
        line: Option<u32>,
        column: Option<u32>,
        language: Option<String>,
        read_only: bool,
        new_window: bool,
        wait: bool,
        /// `-nosession`: the running app takes this launch's value (`NppBigSwitch.cpp:941`).
        no_session: bool,
        /// The rest of what `COPYDATA_PARAMS` carries.
        params: Params,
    },
    /// The open documents, front window first.
    List,
    /// Moves the caret of the active document (1-based line and column).
    Goto { line: u32, column: Option<u32> },
    /// Runs a menu command by `IDM_*` name or numeric id.
    Run { command: String },
    /// The text of an open document, as the editor holds it; never read from disk.
    Text { path: PathBuf },
    /// `tessera -`: standard input as a new untitled document, its bytes decoded as a file's are
    /// (MAC-CLI-1, fixture MAC-06). At most [`MAX_STDIN`] bytes, sent as hex.
    Untitled {
        #[serde(with = "hex_bytes")]
        bytes: Vec<u8>,
    },
    /// `tessera results`: parses diagnostic lines from stdin and shows clickable hits in the
    /// Search Results panel (MAC-CLI-2).
    Results {
        title: Option<String>,
        pattern: Option<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(with = "hex_bytes")]
        bytes: Vec<u8>,
    },
    /// `tessera find --gui`: searches `paths` and displays matches in the Search Results panel.
    Find {
        query: String,
        paths: Vec<PathBuf>,
        mode: SearchMode,
        match_case: bool,
        whole_word: bool,
    },
    /// `tessera diff <left> <right>`: compares two files in Tessera (MAC-DIFF-1).
    Diff { left: PathBuf, right: PathBuf },
}

/// Search mode for `tessera find` (`MAC-CLI-2`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    #[default]
    Normal,
    Extended,
    Regex,
}

/// The most bytes `tessera -` reads from standard input.
pub const MAX_STDIN: usize = 8 << 20;

/// One request line: a hex-encoded [`MAX_STDIN`] and room for the rest.
const MAX_REQUEST_LINE: u64 = 2 * MAX_STDIN as u64 + (1 << 20);

mod hex_bytes {
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.len() > crate::MAX_STDIN * 2 {
            return Err(serde::de::Error::custom("payload exceeds 8 MiB limit"));
        }
        hex::decode(text).map_err(serde::de::Error::custom)
    }
}

/// Reads standard input for `tessera -`, refusing more than [`MAX_STDIN`] bytes rather than
/// opening part of it.
pub fn read_stdin(input: impl io::Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    io::Read::take(input, MAX_STDIN as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read standard input: {error}"))?;
    if bytes.len() > MAX_STDIN {
        return Err(format!(
            "standard input is over {} MiB, the most Tessera opens from it; save it to a file and open that",
            MAX_STDIN >> 20
        ));
    }
    Ok(bytes)
}

/// What `COPYDATA_PARAMS` gives a running Notepad++ beyond the files, line, column, language,
/// `-ro` and `-nosession` (`CmdLineParamsDTO`, `Parameters.h:222-258`), read by
/// `loadCommandlineParams` (`Notepad_plus.cpp:7098-7206`). The other flags act only on the
/// instance they start ([`Launch::args`]), as a later Notepad++ hands over its files and exits
/// (`winmain.cpp:868-943`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Params {
    /// Identifies the invocation whose command line the starting process may have received.
    pub startup_id: Option<String>,
    /// `-p<position>`: the caret's byte offset in each opened file (`Notepad_plus.cpp:7160`).
    pub position: Option<u64>,
    /// `-pluginMessage=<text>`: every running plugin gets it (`NppBigSwitch.cpp:930-937`).
    pub plugin_message: Option<String>,
    /// `-r` (`winmain.cpp:352, 738`): a wildcard matches in sub-folders too.
    pub recursive: bool,
    /// `-openFoldersAsWorkspace` (`winmain.cpp:356, 739`).
    pub folders_as_workspace: bool,
    /// `-openSession` (`winmain.cpp:351, 737`): the one path is a session file.
    pub session: bool,
    /// `-udl=<name>` (`winmain.cpp:359, 792-804`).
    pub udl: Option<String>,
    /// `-monitor` (`winmain.cpp:361, 740`).
    pub monitor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    /// The file's path, or the untitled name ("new 1").
    pub name: String,
    pub dirty: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub error: Option<String>,
    pub documents: Vec<Document>,
    pub text: Option<String>,
}

impl Reply {
    pub fn refused(error: impl Into<String>) -> Reply {
        Reply {
            error: Some(error.into()),
            ..Reply::default()
        }
    }
}

pub const USAGE: &str =
    "usage: tessera [open|wait] <files> [-nLINE] [-cCOL] [-pPOS] [-lLANG] [-ro] [-multiInst] [-nosession]
         [-r] [-udl=NAME] [-monitor] [-openSession] [-openFoldersAsWorkspace] [-pluginMessage=TEXT]
         [-fullReadOnly] [-fullReadOnlySavingForbidden] [-monitoringMode] [-z ARG REST...]
       tessera list
       tessera goto <line> [col]
       tessera run <IDM_* name or id>
       tessera text <file>
       tessera diff <left> <right>
       tessera find <query> <paths...> [-g|--regex] [-e|--extended] [-n|--case] [-w|--word] [--gui]
       <command> | tessera results [-p PATTERN] [-t TITLE]
       <command> | tessera -";

/// Arguments for `tessera find`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindArgs {
    pub query: String,
    pub paths: Vec<PathBuf>,
    pub mode: SearchMode,
    pub match_case: bool,
    pub whole_word: bool,
    pub gui: bool,
}

/// What the command line asks for: a request and how to start the app if none answers, or the
/// usage text.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Request(Request, Launch),
    /// `tessera -`: the request is [`Request::Untitled`] with what [`read_stdin`] reads.
    Stdin,
    /// `tessera results`: reads stdin up to [`MAX_STDIN`] and sends [`Request::Results`].
    Results {
        title: Option<String>,
        pattern: Option<String>,
    },
    /// `tessera find` without `--gui`: searches locally and prints `file:line: text`.
    LocalFind(FindArgs),
    Help,
}

/// The options for an app this CLI starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// `-nosession` (`winmain.cpp:345, 733`): the started app neither loads the last session nor
    /// saves it at exit (`Notepad_plus_Window.cpp:93, 185`; `NppBigSwitch.cpp:3040`). A running
    /// app takes it from the open request instead (`Request::Open::no_session`, MAC-CLI-1).
    pub no_session: bool,
    /// The started app's command line, as a first Notepad++ reads its own (`winmain.cpp:638-830`,
    /// `loadCommandlineParams`, `Notepad_plus.cpp:7098-7206`): every flag Tessera reads, in the
    /// order given, the paths made absolute against the CLI's folder (the files, `-settingsDir=`,
    /// `-qf=`), `-n 12` as `-n12`. The app opens the files and applies the flags in its own
    /// launch order, the quote after the files (CLI-APP-3), so nothing races a second request.
    pub args: Vec<String>,
}

pub const STARTUP_ARG: &str = "--tessera-cli-startup=";

/// Mark a CLI-started process. An open also carries the ID so it can use that launch's result.
pub fn mark_startup(request: &mut Request, launch: &mut Launch) {
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default();
    let id = format!("{}-{}", std::process::id(), now.as_nanos());
    launch.args.push(format!("{STARTUP_ARG}{id}"));
    if let Request::Open { params, .. } = request {
        params.startup_id = Some(id);
    }
}

/// Remove the private launch marker before reading Notepad++'s command line.
pub fn take_startup_id(args: &mut Vec<String>) -> Option<String> {
    let id = args.last()?.strip_prefix(STARTUP_ARG)?.to_owned();
    args.pop();
    Some(id)
}

/// Like [`start_command`], but canonicalizes `me` and refuses if the resolved target would
/// re-invoke `me` itself (e.g. an unbundled symlink whose fallback points back at the CLI).
pub fn checked_start_command(
    launch: Launch,
    me: &Path,
    app: Option<std::ffi::OsString>,
) -> io::Result<std::process::Command> {
    let me = std::fs::canonicalize(me)?;
    if let Some(ref target) = app
        && std::fs::canonicalize(target).is_ok_and(|resolved| resolved == me)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to spawn tessera-cli recursively",
        ));
    }
    let bundle = me
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"));
    if app.is_none() && bundle.is_none() {
        let fallback = me.parent().unwrap_or(Path::new(".")).join("tessera");
        if fallback == me || std::fs::canonicalize(&fallback).is_ok_and(|resolved| resolved == me) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to spawn tessera-cli recursively",
            ));
        }
    }
    Ok(start_command(launch, &me, app))
}

/// Escapes control (`C0`, `DEL`, `C1`), format (`Cf`), and backslash characters in a document
/// name printed by `list`, preventing terminal/agent output spoofing.
pub fn escape_list_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '\\' {
            out.push_str("\\\\");
        } else if is_control_or_format(c) {
            for escaped in c.escape_default() {
                out.push(escaped);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Escapes terminal control and format characters in document text printed to an interactive
/// terminal, preserving line breaks (`\n`) and tabs (`\t`) so readable text stays readable.
pub fn escape_terminal_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !matches!(c, '\n' | '\t') && is_control_or_format(c) {
            for escaped in c.escape_default() {
                out.push(escaped);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn is_control_or_format(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x00AD
                | 0x0600..=0x0605
                | 0x061C
                | 0x06DD
                | 0x070F
                | 0x0890..=0x0891
                | 0x08E2
                | 0x180E
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x2064
                | 0x2066..=0x206F
                | 0xFEFF
                | 0xFFF9..=0xFFFB
                | 0x110BD
                | 0x110CD
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0001
                | 0xE0020..=0xE007F
        )
}

/// How the CLI at `me` starts the app (`app` is `TESSERA_APP`): that program, else the bundle the
/// CLI sits in through `open -g -a` (so Launch Services owns it), else the `tessera` binary beside
/// it; with `-nosession` and [`Launch::args`] passed on.
pub fn start_command(
    launch: Launch,
    me: &Path,
    app: Option<std::ffi::OsString>,
) -> std::process::Command {
    use std::process::Command;
    let bundle = me
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"));
    let mut command = match (app, bundle) {
        (Some(app), _) => Command::new(app),
        (None, Some(bundle)) => {
            let mut open = Command::new("/usr/bin/open");
            open.arg("-g").arg("-a").arg(bundle);
            if launch.no_session || !launch.args.is_empty() {
                open.arg("--args");
            }
            open
        }
        (None, None) => Command::new(me.parent().unwrap_or(Path::new(".")).join("tessera")),
    };
    if launch.no_session {
        command.arg("-nosession");
    }
    command.args(&launch.args);
    command
}

/// Parses the arguments after the program name. Relative paths are made absolute against `cwd`.
///
/// Bare arguments mean `open`. Notepad++'s flags are single-dash and take their value attached
/// (`-n12`, `getParamVal`, `winmain.cpp:229–243`); `-n 12` with the value apart is also taken,
/// as the CLI's own usage writes it. `-multiInst`, `-ro` and `-nosession` are Notepad++'s
/// (`winmain.cpp:340–345`, read at `722–733`); `-n`, `-c` at `759–760`; `-l` at `267–273`.
/// Notepad++ ignores a flag it does not know; so does Tessera, rather than open a file named `-x`.
pub fn parse(args: &[String], cwd: &Path) -> Result<Parsed, String> {
    let (command, rest) = match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => return Ok(Parsed::Help),
        Some("-") => return standard_input(&args[1..]),
        Some(
            c @ ("open" | "wait" | "list" | "goto" | "run" | "text" | "results" | "find" | "diff"),
        ) => (c, &args[1..]),
        Some(_) => ("open", args),
    };
    let request = match command {
        "list" => {
            no_more(rest)?;
            Request::List
        }
        "goto" => {
            let line = number(rest.first(), "goto needs a line number")?;
            let column = rest
                .get(1)
                .map(|c| number(Some(c), "the column must be a number"))
                .transpose()?;
            no_more(rest.get(2..).unwrap_or_default())?;
            Request::Goto { line, column }
        }
        "run" => match rest {
            [command] => Request::Run {
                command: command.clone(),
            },
            _ => return Err("run needs one command".into()),
        },
        "text" => match rest {
            [path] => Request::Text {
                path: absolute(path, cwd),
            },
            _ => return Err("text needs one file".into()),
        },
        "diff" => match rest {
            [left, right] => Request::Diff {
                left: absolute(left, cwd),
                right: absolute(right, cwd),
            },
            _ => return Err("diff needs two files".into()),
        },
        "results" => return parse_results(rest),
        "find" => return parse_find(rest, cwd),
        _ => {
            let (request, launch) = open(rest, cwd, command == "wait")?;
            return Ok(Parsed::Request(request, launch));
        }
    };
    Ok(Parsed::Request(request, Launch::default()))
}

fn parse_results(rest: &[String]) -> Result<Parsed, String> {
    let (mut pattern, mut title) = (None, None);
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-p" | "--pattern" => {
                let value = iter.next().ok_or("-p needs a regex pattern")?;
                pattern = Some(value.clone());
            }
            "-t" | "--title" => {
                let value = iter.next().ok_or("-t needs a title")?;
                title = Some(value.clone());
            }
            other => return Err(format!("unexpected results argument {other}")),
        }
    }
    Ok(Parsed::Results { title, pattern })
}

fn parse_find(rest: &[String], cwd: &Path) -> Result<Parsed, String> {
    let mut mode = SearchMode::Normal;
    let (mut match_case, mut whole_word, mut gui) = (false, false, false);
    let mut positionals: Vec<&str> = Vec::new();
    let mut switches = true;
    for arg in rest {
        if switches && arg == "--" {
            switches = false;
            continue;
        }
        if switches && arg.starts_with('-') {
            match arg.as_str() {
                "-g" | "--regex" => mode = SearchMode::Regex,
                "-e" | "--extended" => mode = SearchMode::Extended,
                "-n" | "--case" => match_case = true,
                "-w" | "--word" => whole_word = true,
                "--gui" => gui = true,
                other => return Err(format!("unknown find flag {other}")),
            }
        } else {
            positionals.push(arg);
        }
    }
    let Some((&query, raw_paths)) = positionals.split_first() else {
        return Err("find needs a query and at least one path".into());
    };
    if raw_paths.is_empty() {
        return Err("find needs at least one path".into());
    }
    let paths: Vec<PathBuf> = raw_paths.iter().map(|p| absolute(p, cwd)).collect();
    if gui {
        Ok(Parsed::Request(
            Request::Find {
                query: query.to_owned(),
                paths,
                mode,
                match_case,
                whole_word,
            },
            Launch::default(),
        ))
    } else {
        Ok(Parsed::LocalFind(FindArgs {
            query: query.to_owned(),
            paths,
            mode,
            match_case,
            whole_word,
            gui: false,
        }))
    }
}

fn read_regular_file_bounded(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= max_bytes).then_some(buf)
}

fn line_starts_eol_aware(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut starts = vec![0usize];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
            starts.push(i);
        } else if bytes[i] == b'\n' {
            i += 1;
            starts.push(i);
        } else {
            i += 1;
        }
    }
    starts
}

/// Collects structured `tessera find` matches across files without opening the GUI.
pub fn collect_local_find_hits(
    args: &FindArgs,
) -> Result<Vec<npp_core::inspect::DiagnosticHit>, String> {
    use npp_core::codepage::CodePage;
    use npp_core::doc::{self, Encoding, LoadOptions};
    use npp_core::inspect::{DiagnosticHit, DiagnosticKind};
    use npp_core::search::{Mode, Options, Searcher};

    const MAX_HITS: usize = 10_000;
    const MAX_FILE_BYTES: usize = 16 << 20;
    let load_opts = LoadOptions {
        encoding: Encoding::Undecided,
        autodetect: true,
        default_code_page: CodePage::new(1252).expect("Windows-1252"),
    };

    let mode = match args.mode {
        SearchMode::Normal => Mode::Normal,
        SearchMode::Extended => Mode::Extended,
        SearchMode::Regex => Mode::Regex,
    };
    let opts = Options {
        mode,
        match_case: args.match_case,
        whole_word: args.whole_word,
        wrap: false,
        ..Options::default()
    };
    let mut files = Vec::new();
    let mut visited = 0usize;
    for path in &args.paths {
        collect_search_files(path, &mut files, &mut visited, 0);
    }
    let mut results = Vec::new();
    for file in files {
        if results.len() >= MAX_HITS {
            break;
        }
        let Some(bytes) = read_regular_file_bounded(&file, MAX_FILE_BYTES) else {
            continue;
        };
        let Ok(loaded) = doc::load(&bytes, &load_opts) else {
            continue;
        };
        let Ok(view) = doc::view(&loaded.text, &loaded.format) else {
            continue;
        };
        let text = view.text();
        let mut searcher = Searcher::new(text);
        let first = searcher
            .find(
                &args.query,
                0,
                text.len() as isize,
                &opts,
                npp_core::search::Operation::FindNext,
            )
            .map_err(|e| e.to_string())?;
        let Some(mut hit) = first else {
            continue;
        };
        let starts = line_starts_eol_aware(text);
        let file_label = file.to_string_lossy().into_owned();
        while results.len() < MAX_HITS {
            let mut start = hit.start.min(text.len());
            while start > 0 && !text.is_char_boundary(start) {
                start -= 1;
            }
            let row = starts.partition_point(|&s| s <= start).saturating_sub(1);
            let line_no = row + 1;
            let line_start = starts[row];
            let next_start = starts.get(row + 1).copied().unwrap_or(text.len());
            let snippet = text[line_start..next_start].trim_end_matches(['\r', '\n']);
            let trimmed_snippet: String = snippet.chars().take(512).collect();
            results.push(DiagnosticHit {
                file: file_label.clone(),
                line: u32::try_from(line_no).unwrap_or(u32::MAX),
                column: None,
                kind: DiagnosticKind::Note,
                message: trimmed_snippet,
            });
            if next_start >= text.len() || results.len() >= MAX_HITS {
                break;
            }
            let Some(next_hit) = searcher
                .find(
                    &args.query,
                    next_start as isize,
                    text.len() as isize,
                    &opts,
                    npp_core::search::Operation::FindNext,
                )
                .map_err(|e| e.to_string())?
            else {
                break;
            };
            hit = next_hit;
        }
    }
    Ok(results)
}

/// Runs `tessera find` locally without opening the GUI, writing `file:line: text` matches to `out`.
pub fn run_local_find(args: &FindArgs, mut out: impl io::Write) -> Result<usize, String> {
    let hits = collect_local_find_hits(args)?;
    for hit in &hits {
        writeln!(
            out,
            "{}:{}: {}",
            escape_list_name(&hit.file),
            hit.line,
            escape_list_name(&hit.message)
        )
        .map_err(|e| format!("failed to write find output: {e}"))?;
    }
    Ok(hits.len())
}

fn collect_search_files(path: &Path, out: &mut Vec<PathBuf>, visited: &mut usize, depth: usize) {
    const MAX_SEARCH_FILES: usize = 10_000;
    const MAX_SEARCH_VISITED: usize = 50_000;
    if depth > 32 || out.len() >= MAX_SEARCH_FILES {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_file() {
        out.push(path.to_path_buf());
        return;
    }
    if !meta.is_dir() || *visited >= MAX_SEARCH_VISITED {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut children = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        if *visited >= MAX_SEARCH_VISITED || out.len() + children.len() >= MAX_SEARCH_FILES {
            break;
        }
        *visited += 1;
        let p = entry.path();
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_none_or(|n| !n.starts_with('.'))
        {
            children.push(p);
        }
    }
    children.sort();
    for child in children {
        if out.len() >= MAX_SEARCH_FILES {
            break;
        }
        collect_search_files(&child, out, visited, depth + 1);
    }
}

fn open(args: &[String], cwd: &Path, wait: bool) -> Result<(Request, Launch), String> {
    let (mut line, mut column, mut language) = (None, None, None);
    let (mut read_only, mut new_window) = (false, false);
    let mut launch = Launch::default();
    let mut params = Params::default();
    let mut paths = Vec::new();
    let args = notepad_style(args.to_vec());
    let mut args = args.iter().peekable();
    let mut switches = true;
    while let Some(arg) = args.next() {
        if !switches || !arg.starts_with('-') || arg == "-" {
            let path = absolute(arg, cwd);
            launch.args.push(path.to_string_lossy().into_owned());
            paths.push(path);
            continue;
        }
        if let Some(name) = arg.strip_prefix("-udl=") {
            // winmain.cpp:792-804: the first one, its enclosing quotes stripped.
            if params.udl.is_none() {
                params.udl = Some(unquoted(name).to_owned());
            }
            launch.args.push(arg.clone());
            continue;
        }
        match arg.as_str() {
            "--" => switches = false,
            "-multiInst" => {
                new_window = true;
                launch.args.push(arg.clone());
            }
            "-nosession" => launch.no_session = true,
            // What `CmdLineParamsDTO` carries to a running app, which a starting one reads too.
            "-ro" | "-r" | "-openFoldersAsWorkspace" | "-openSession" | "-monitor" => {
                match arg.as_str() {
                    "-ro" => read_only = true,
                    "-r" => params.recursive = true,
                    "-openFoldersAsWorkspace" => params.folders_as_workspace = true,
                    "-openSession" => params.session = true,
                    _ => params.monitor = true,
                }
                launch.args.push(arg.clone());
            }
            // Only a starting app reads these (`winmain.cpp:722-791`, none in `CmdLineParamsDTO`);
            // `isInList` and `getParamValFromString` take them before the one-letter flags.
            "-fullReadOnly"
            | "-fullReadOnlySavingForbidden"
            | "-monitoringMode"
            | "-noPlugin"
            | "-notabbar"
            | "-systemtray"
            | "-loadingTime"
            | "--help"
            | "-alwaysOnTop" => launch.args.push(arg.clone()),
            _ if ["-titleAdd=", "-qn=", "-qt=", "-qSpeed"]
                .iter()
                .any(|flag| arg.starts_with(flag)) =>
            {
                launch.args.push(arg.clone());
            }
            // A path the started app, in another folder, reads as this one would, its quotes
            // stripped as the app strips them.
            _ if let Some((flag, path)) = ["-settingsDir=", "-qf="]
                .iter()
                .find_map(|flag| Some((*flag, arg.strip_prefix(flag)?))) =>
            {
                let path = unquoted_ends(path);
                let path = if path.is_empty() {
                    String::new()
                } else {
                    absolute(path, cwd).to_string_lossy().into_owned()
                };
                launch.args.push(format!("{flag}{path}"));
            }
            // winmain.cpp:747-756: the first one, its enclosing quotes stripped.
            _ if arg.starts_with("-pluginMessage=") => {
                let text = unquoted(&arg["-pluginMessage=".len()..]);
                params.plugin_message.get_or_insert_with(|| text.to_owned());
                launch.args.push(arg.clone());
            }
            // winmain.cpp:823-828: these never go to a running instance.
            "-export=functionList" | "-quickPrint" => {
                return Err(format!(
                    "{arg} starts a Tessera of its own: run the app with it"
                ));
            }
            _ => {
                // `getParamVal` compares the one character after the dash (`winmain.cpp:237`),
                // which may be a multibyte one: split on its boundary, never on a byte.
                let mut chars = arg[1..].chars();
                let flag = chars.next().unwrap_or_default();
                let value = chars.as_str();
                let value = match (value.is_empty(), args.peek()) {
                    (true, Some(_)) if matches!(flag, 'n' | 'c') => {
                        args.next().cloned().unwrap_or_default()
                    }
                    _ => value.to_string(),
                };
                match flag {
                    'n' => line = Some(number(Some(&value), "-n needs a line number")?),
                    'c' => column = Some(number(Some(&value), "-c needs a column number")?),
                    'l' if !value.is_empty() => language = Some(value.clone()),
                    // `getNumberFromParam('x'/'y')` and `-L` (`winmain.cpp:744, 762-763`).
                    'x' | 'y' | 'L' => {}
                    'p' => {
                        let position = value.parse().map_err(|_| "-p needs a byte position")?;
                        params.position = Some(position);
                    }
                    _ => continue,
                }
                // Attached, as the app reads it (`getParamVal`, `winmain.cpp:229-243`).
                launch.args.push(format!("-{flag}{value}"));
            }
        }
    }
    if wait && paths.is_empty() {
        return Err("wait needs at least one file".into());
    }
    Ok((
        Request::Open {
            paths,
            line,
            column,
            language,
            read_only,
            new_window,
            wait,
            no_session: launch.no_session,
            params,
        },
        launch,
    ))
}

/// `tessera -` takes nothing else: the document it makes has no file for a flag to act on.
fn standard_input(rest: &[String]) -> Result<Parsed, String> {
    match rest.first() {
        Some(extra) => Err(format!("tessera - takes no other argument, not {extra}")),
        None => Ok(Parsed::Stdin),
    }
}

fn number(arg: Option<&String>, error: &str) -> Result<u32, String> {
    arg.and_then(|a| a.parse().ok()).ok_or_else(|| error.into())
}

fn no_more(rest: &[String]) -> Result<(), String> {
    match rest.first() {
        Some(extra) => Err(format!("unexpected argument {extra}")),
        None => Ok(()),
    }
}

fn absolute(path: &str, cwd: &Path) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// The socket path: `TESSERA_CLI_SOCKET`, or [`SOCKET_NAME`] in the per-user temp folder
/// (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, which only the user can enter).
pub fn socket_path() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os(SOCKET_ENV) {
        return Ok(PathBuf::from(path));
    }
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the buffer is writable for its whole length, which is passed.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if len == 0 || len > buffer.len() {
        return Err(io::Error::other("no per-user temp folder"));
    }
    buffer.truncate(len - 1);
    let folder = String::from_utf8(buffer).map_err(io::Error::other)?;
    Ok(Path::new(&folder).join(SOCKET_NAME))
}

/// Refuses a peer that is not this user (`getpeereid(2)`).
pub fn check_peer(stream: &UnixStream) -> io::Result<()> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: the descriptor is the stream's and both out-pointers are valid.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if uid != me {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the socket's peer is uid {uid}, not {me}"),
        ));
    }
    Ok(())
}

/// Opens the socket folder by descriptor (`O_NOFOLLOW | O_DIRECTORY`) and refuses, by `fstat` on
/// that descriptor, one that is not this user's or is open to others, so no other user can swap
/// the entries in it. A link at the folder's own name fails the open.
fn open_folder(folder: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    let refuse = |why: &str| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the socket folder {} {why}", folder.display()),
        )
    };
    // `open(2)` with `O_RDONLY | O_CLOEXEC` and these flags, as std opens every file.
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(folder);
    let dir = match opened {
        Ok(dir) => dir,
        Err(error) => {
            return Err(match error.raw_os_error() {
                Some(libc::ELOOP) => refuse("is a link"),
                Some(libc::ENOTDIR) => refuse("is not a folder"),
                _ => error,
            });
        }
    };
    // `fstat(2)` on the descriptor just opened.
    let stat = dir.metadata()?;
    if !stat.is_dir() {
        return Err(refuse("is not a folder"));
    }
    // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
    if stat.uid() != unsafe { libc::geteuid() } {
        return Err(refuse("belongs to another user"));
    }
    let mode = stat.mode() & 0o777;
    if mode != 0o700 {
        return Err(refuse(&format!("has mode {mode:o}, not 0700")));
    }
    Ok(dir)
}

/// The entry `name` in the folder `dir`, not following a link (`fstatat`,
/// `AT_SYMLINK_NOFOLLOW`); `None` when there is none.
fn entry(dir: &std::fs::File, name: &std::ffi::CStr) -> io::Result<Option<libc::stat>> {
    // SAFETY: `libc::stat` is integers and arrays of integers, for which all zeroes is a value.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is an open descriptor borrowed for the call, `name` is NUL-terminated and
    // outlives it, and `stat` is a live, writable `libc::stat` that `fstatat` fills.
    let result = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        return Ok(Some(stat));
    }
    let error = io::Error::last_os_error();
    match error.kind() {
        io::ErrorKind::NotFound => Ok(None),
        _ => Err(error),
    }
}

/// What an entry at the socket path is, for a refusal.
fn kind(stat: &libc::stat) -> &'static str {
    match stat.st_mode & libc::S_IFMT {
        libc::S_IFLNK => "a link",
        libc::S_IFREG => "a regular file",
        libc::S_IFDIR => "a folder",
        libc::S_IFSOCK => "another user's socket",
        _ => "a special file",
    }
}

/// Binds the socket at mode 0600 in a folder [`open_folder`] accepts. An entry already at the path
/// is removed only when `fstatat` on the folder's descriptor shows a socket of this user that no
/// app answers on (stale), and then by `unlinkat` on that descriptor, so a path swapped meanwhile
/// cannot redirect the removal; one that answers belongs to a running app, and anything else is
/// refused by kind. The override path (`TESSERA_CLI_SOCKET`) goes the same way.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    bind_with(path, |path| UnixStream::connect(path).is_ok())
}

/// [`bind`], with `answers` probing whether an app answers on a socket of this user at `path`.
fn bind_with(path: &Path, answers: impl FnOnce(&Path) -> bool) -> io::Result<UnixListener> {
    use std::os::unix::ffi::OsStrExt as _;
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other(format!("{} has no folder", path.display())))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other(format!("{} has no file name", path.display())))?;
    let name = std::ffi::CString::new(name.as_bytes()).map_err(io::Error::other)?;
    let dir = open_folder(folder)?;
    // Hold the directory lock through listen, so competing starts never probe a socket
    // while its owner is still binding it.
    dir.lock()?;
    if let Some(stat) = entry(&dir, &name)? {
        // SAFETY: geteuid has no preconditions.
        let mine = stat.st_uid == unsafe { libc::geteuid() };
        if !(stat.st_mode & libc::S_IFMT == libc::S_IFSOCK && mine) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} is {}, not Tessera's socket; it is left alone",
                    path.display(),
                    kind(&stat)
                ),
            ));
        }
        if answers(path) {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another Tessera answers on the socket",
            ));
        }
        // The probe connects by path; only the entry checked, still in the folder checked, goes.
        match entry(&dir, &name)? {
            Some(again) if (again.st_dev, again.st_ino) == (stat.st_dev, stat.st_ino) => {
                // SAFETY: the descriptor is open and `name` is NUL-terminated.
                if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "{} changed while it was checked; it is left alone",
                        path.display()
                    ),
                ));
            }
        }
    }
    // The socket is 0600 from the moment it exists: no chmod by path afterwards, which a link
    // swapped in could redirect. The umask is the process's: binds take turns, so one cannot
    // restore another's 0177, and it is restored at once.
    static UMASK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = UMASK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: umask has no preconditions.
    let previous = unsafe { libc::umask(0o177) };
    let bound = UnixListener::bind(path);
    // SAFETY: as above.
    unsafe { libc::umask(previous) };
    bound
}

/// One accepted connection: its request, and the way to answer it once.
pub struct Incoming {
    pub request: Request,
    stream: UnixStream,
    /// Reply writers running for this listener (at most [`MAX_REPLY_WRITERS`]).
    writers: Arc<AtomicUsize>,
}

impl Incoming {
    /// Sends `reply` from a thread of its own, so the caller (the app's UI task) never waits on
    /// the client. A client that reads nothing for [`REPLY_TIMEOUT`] is dropped, and one answered
    /// while [`MAX_REPLY_WRITERS`] replies are being written is dropped unanswered.
    pub fn reply(self, reply: &Reply) {
        /// Frees the writer's slot however the writer ends.
        struct Slot(Arc<AtomicUsize>);
        impl Drop for Slot {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::AcqRel);
            }
        }
        if self.writers.fetch_add(1, Ordering::AcqRel) >= MAX_REPLY_WRITERS {
            self.writers.fetch_sub(1, Ordering::AcqRel);
            log_debug("tessera-cli reply: too many replies in flight; client dropped");
            return;
        }
        let slot = Slot(self.writers);
        let mut line = serde_json::to_vec(reply).unwrap_or_default();
        line.push(b'\n');
        let mut stream = self.stream;
        let sent = std::thread::Builder::new()
            .name("tessera-cli-reply".into())
            .spawn(move || {
                let _slot = slot;
                if let Err(error) = write_by(&mut stream, &line, Instant::now() + REPLY_TIMEOUT) {
                    log_debug(&format!("tessera-cli reply: {error}"));
                }
            });
        if let Err(error) = sent {
            log_debug(&format!("tessera-cli reply thread: {error}"));
        }
    }
}

/// How many replies one listener writes at once; a client answered while that many are being
/// written is dropped unanswered, so clients that stop reading cannot make the app start threads
/// without end.
pub const MAX_REPLY_WRITERS: usize = 8;

/// How long a whole reply may take before the client is dropped.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Writes all of `bytes` by `deadline` or fails: each write may wait only for what is left, since
/// a socket write timeout alone restarts whenever a write makes some progress.
fn write_by(stream: &mut UnixStream, mut bytes: &[u8], deadline: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the client stopped reading"))?;
        stream.set_write_timeout(Some(left))?;
        match stream.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn log_debug(message: &str) {
    if std::env::var_os("TESSERA_CLI_DEBUG").is_some() {
        eprintln!("{message}");
    }
}

/// Accepts connections until the listener fails, handing each checked request to `handle` on the
/// accepting thread. A peer of another user, or a line that is no request, is answered with a
/// refusal and dropped.
pub fn serve(listener: UnixListener, mut handle: impl FnMut(Incoming)) {
    let writers = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let writers = Arc::clone(&writers);
        match read_request(&stream) {
            Ok(request) => handle(Incoming {
                request,
                stream,
                writers,
            }),
            Err(error) => Incoming {
                request: Request::List,
                stream,
                writers,
            }
            .reply(&Reply::refused(error.to_string())),
        }
    }
}

/// How long a whole request read may take before the client is dropped.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

fn read_request(stream: &UnixStream) -> io::Result<Request> {
    check_peer(stream)?;
    let line = read_line_by(stream, MAX_REQUEST_LINE, Instant::now() + REQUEST_TIMEOUT)?;
    serde_json::from_str(&line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Reads a single `\n`-terminated line of at most `max_bytes` by `deadline`: each read may wait
/// only for what is left, since a socket read timeout alone restarts whenever a read makes some
/// progress.
fn read_line_by(mut stream: &UnixStream, max_bytes: u64, deadline: Instant) -> io::Result<String> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if bytes.len() as u64 >= max_bytes {
            break;
        }
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the client took too long to send a request",
                )
            })?;
        stream.set_read_timeout(Some(left))?;
        let cap = ((max_bytes - bytes.len() as u64) as usize).min(buf.len());
        match stream.read(&mut buf[..cap]) {
            Ok(0) => break,
            Ok(n) => {
                if let Some(pos) = buf[..n].iter().position(|&b| b == b'\n') {
                    bytes.extend_from_slice(&buf[..=pos]);
                    break;
                }
                bytes.extend_from_slice(&buf[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Sends `request` and waits for the reply (no time limit: `wait` blocks until documents close).
pub fn call(stream: UnixStream, request: &Request) -> io::Result<Reply> {
    check_peer(&stream)?;
    let mut line = serde_json::to_vec(request).map_err(io::Error::other)?;
    line.push(b'\n');
    (&stream).write_all(&line)?;
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Tessera closed the connection",
        ));
    }
    serde_json::from_str(&answer).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Connects to the app, starting it with `start` when nothing answers, then waiting up to `limit`
/// for its socket.
pub fn connect_or_start(
    path: &Path,
    start: impl FnOnce() -> io::Result<()>,
    limit: Duration,
) -> io::Result<UnixStream> {
    match UnixStream::connect(path) {
        Ok(stream) => return Ok(stream),
        // Only "nothing listens there" starts the app; any other failure (a path too long for a
        // socket, no permission) would fail for the started app too.
        Err(error)
            if !matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(error);
        }
        Err(_) => {}
    }
    start()?;
    let deadline = Instant::now() + limit;
    loop {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(error) if Instant::now() >= deadline => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("Tessera did not start within {limit:?}: {error}"),
                ));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
    }

    fn parsed(list: &[&str]) -> Request {
        match parse(&args(list), Path::new("/work")).expect("parses") {
            Parsed::Request(request, _) => request,
            Parsed::Help | Parsed::Stdin | Parsed::Results { .. } | Parsed::LocalFind(_) => {
                panic!("no request")
            }
        }
    }

    #[test]
    fn bare_files_open_with_notepad_plus_plus_flags() {
        assert_eq!(
            parsed(&[
                "a.txt",
                "-n12",
                "-c3",
                "-lpython",
                "-ro",
                "-multiInst",
                "-nosession",
                "/b"
            ]),
            Request::Open {
                paths: vec!["/work/a.txt".into(), "/b".into()],
                line: Some(12),
                column: Some(3),
                language: Some("python".into()),
                read_only: true,
                new_window: true,
                wait: false,
                no_session: true,
                params: Default::default(),
            }
        );
    }

    fn launch(list: &[&str]) -> Launch {
        match parse(&args(list), Path::new("/work")).expect("parses") {
            Parsed::Request(_, launch) => launch,
            Parsed::Help | Parsed::Stdin | Parsed::Results { .. } | Parsed::LocalFind(_) => {
                panic!("no request")
            }
        }
    }

    /// `-nosession` (`winmain.cpp:345, 733`) is for the app the CLI starts, and an open request
    /// carries it to a running app (`NppBigSwitch.cpp:941`); after `--` it is a file.
    #[test]
    fn nosession_is_a_launch_option() {
        let with = |no_session: bool, file: &str| Launch {
            no_session,
            args: vec![file.to_owned()],
        };
        assert_eq!(launch(&["a.txt", "-nosession"]), with(true, "/work/a.txt"));
        assert_eq!(launch(&["wait", "-nosession", "a"]), with(true, "/work/a"));
        assert_eq!(launch(&["a.txt"]), with(false, "/work/a.txt"));
        assert_eq!(
            launch(&["--", "-nosession"]),
            with(false, "/work/-nosession")
        );
        assert_eq!(launch(&["list"]), Launch::default());
    }

    /// A CLI launch with `-nosession` starts the app with `-nosession`, so it neither loads nor
    /// saves the session (`Notepad_plus_Window.cpp:93, 185`; `NppBigSwitch.cpp:3040`), whichever
    /// way it is started; without the flag the app starts plainly.
    #[test]
    fn a_nosession_launch_starts_the_app_with_nosession() {
        let words = |command: &std::process::Command| {
            std::iter::once(command.get_program())
                .chain(command.get_args())
                .map(|w| w.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let quiet = Launch {
            no_session: true,
            ..Launch::default()
        };
        let cli = Path::new("/A/Tessera.app/Contents/MacOS/tessera-cli");
        assert_eq!(
            words(&start_command(quiet.clone(), cli, None)),
            [
                "/usr/bin/open",
                "-g",
                "-a",
                "/A/Tessera.app",
                "--args",
                "-nosession"
            ]
        );
        assert_eq!(
            words(&start_command(Launch::default(), cli, None)),
            ["/usr/bin/open", "-g", "-a", "/A/Tessera.app"]
        );
        let bare = Path::new("/build/debug/tessera-cli");
        assert_eq!(
            words(&start_command(quiet.clone(), bare, None)),
            ["/build/debug/tessera", "-nosession"]
        );
        assert_eq!(
            words(&start_command(
                quiet.clone(),
                bare,
                Some("/x/tessera".into())
            )),
            ["/x/tessera", "-nosession"]
        );
        assert_eq!(
            words(&start_command(Launch::default(), bare, None)),
            ["/build/debug/tessera"]
        );
    }

    /// How files open: what `COPYDATA_PARAMS` carries to a running app (`CmdLineParamsDTO`,
    /// `Parameters.h:223-259`) goes in the request; what only a starting app reads
    /// (`Notepad_plus_Window.cpp:94-95, 177-178`) goes to the app the CLI starts; `-z` keeps the
    /// rest as one file (`winmain.cpp:103-200, 386-400`).
    #[test]
    fn the_flags_of_how_files_open_go_where_notepad_plus_plus_sends_them() {
        let Request::Open { paths, params, .. } = parsed(&[
            "-r",
            "-openFoldersAsWorkspace",
            "-openSession",
            "-udl=\"My Lang\"",
            "-monitor",
            "-fullReadOnly",
            "-fullReadOnlySavingForbidden",
            "-monitoringMode",
            "-notepadStyleCmdline",
            "-z",
            "/Applications/TextEdit.app",
            "my",
            "file.txt",
        ]) else {
            panic!("open")
        };
        assert_eq!(paths, vec![PathBuf::from("/work/my file.txt")]);
        assert_eq!(
            params,
            Params {
                recursive: true,
                folders_as_workspace: true,
                session: true,
                udl: Some("My Lang".into()),
                monitor: true,
                ..Params::default()
            }
        );
        let started = launch(&[
            "-fullReadOnly",
            "-fullReadOnlySavingForbidden",
            "-monitoringMode",
            "a",
        ]);
        assert_eq!(
            started.args,
            [
                "-fullReadOnly",
                "-fullReadOnlySavingForbidden",
                "-monitoringMode",
                "/work/a"
            ]
        );
        let cli = Path::new("/build/debug/tessera-cli");
        let command = start_command(started, cli, None);
        let words: Vec<_> = command
            .get_args()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            words,
            [
                "-fullReadOnly",
                "-fullReadOnlySavingForbidden",
                "-monitoringMode",
                "/work/a"
            ]
        );
    }

    /// `-openFoldersAsWorkspace` (`winmain.cpp:356, 739`): an app the CLI starts reads it from
    /// its own command line with the folders, as a first Notepad++ instance does
    /// (`Notepad_plus_Window.cpp:330-336`); a running one is only sent the request.
    #[test]
    fn a_started_app_gets_open_folders_as_workspace_with_the_folders() {
        let started = launch(&["-openFoldersAsWorkspace", "d", "/e"]);
        let cli = Path::new("/build/debug/tessera-cli");
        let words: Vec<_> = start_command(started, cli, None)
            .get_args()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(words, ["-openFoldersAsWorkspace", "/work/d", "/e"]);
        let plain: Vec<_> = start_command(launch(&["d"]), cli, None)
            .get_args()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(plain, ["/work/d"], "a folder alone opens its files");
    }

    /// An app the CLI starts reads the files and how they open from its own command line, as a
    /// first Notepad++ does (`loadCommandlineParams`, `Notepad_plus.cpp:7098-7206`), so the
    /// launch opens them before its quote (`Notepad_plus_Window.cpp:323-327, 361-416`) and no
    /// second request races it: each flag as the app reads it, in the order given, the files made
    /// absolute, `-n 12` attached, `-z`'s rest one file, an unknown flag left out. The CLI then
    /// marks the request and its startup arguments with the same invocation ID, keeping `wait`.
    #[test]
    fn a_started_app_gets_the_files_and_how_they_open() {
        let given = [
            "-nosession",
            "a.txt",
            "-n",
            "12",
            "-c3",
            "-lpython",
            "-ro",
            "-p40",
            "-udl=\"My Lang\"",
            "-monitor",
            "-r",
            "-openSession",
            "-pluginMessage=\"hi there\"",
            "-qt=quote and file 9",
            "-é",
            "/b",
            "--",
            "-c",
        ];
        let started = launch(&given);
        assert!(started.no_session);
        assert_eq!(
            started.args,
            [
                "/work/a.txt",
                "-n12",
                "-c3",
                "-lpython",
                "-ro",
                "-p40",
                "-udl=\"My Lang\"",
                "-monitor",
                "-r",
                "-openSession",
                "-pluginMessage=\"hi there\"",
                "-qt=quote and file 9",
                "/b",
                "/work/-c",
            ]
        );
        assert_eq!(
            launch(&["-z", "/Applications/TextEdit.app", "my", "file.txt"]).args,
            ["/work/my file.txt"]
        );
        let mut started = launch(&["wait", "a.txt"]);
        let mut request = parsed(&["wait", "a.txt"]);
        mark_startup(&mut request, &mut started);
        let Request::Open {
            paths,
            params,
            wait,
            ..
        } = request
        else {
            panic!("an open");
        };
        assert!(wait);
        assert_eq!(paths, [PathBuf::from("/work/a.txt")]);
        assert!(params.startup_id.is_some());
        assert_eq!(params.startup_id, take_startup_id(&mut started.args));
        assert_eq!(started.args, ["/work/a.txt"]);
    }

    /// A first Notepad++ reads every flag from its own command line; a running one gets only what
    /// `CmdLineParamsDTO` carries (`Parameters.h:222-258`, sent at `winmain.cpp:883-940`). So an
    /// app the CLI starts is handed each of the others as given, with `-settingsDir=` and `-qf=`
    /// made absolute against the CLI's folder, as Notepad++ reads them against its own
    /// (`winmain.cpp:323, 769-778`).
    #[test]
    fn a_started_app_gets_every_flag_only_an_instance_reads() {
        let given = [
            "-multiInst",
            "-noPlugin",
            "-notabbar",
            "-systemtray",
            "-loadingTime",
            "--help",
            "-alwaysOnTop",
            "-x10",
            "-y-20",
            "-titleAdd=\"my run\"",
            "-Lfr",
            "-settingsDir=\"my settings\"",
            "-qn=random",
            "-qt=\"typed text\"",
            "-qf=quote.txt",
            "-qSpeed3",
            "-fullReadOnly",
            "a.txt",
        ];
        let started = launch(&given);
        let cli = Path::new("/build/debug/tessera-cli");
        let words: Vec<_> = start_command(started, cli, None)
            .get_args()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            words,
            [
                "-multiInst",
                "-noPlugin",
                "-notabbar",
                "-systemtray",
                "-loadingTime",
                "--help",
                "-alwaysOnTop",
                "-x10",
                "-y-20",
                "-titleAdd=\"my run\"",
                "-Lfr",
                "-settingsDir=/work/my settings",
                "-qn=random",
                "-qt=\"typed text\"",
                "-qf=/work/quote.txt",
                "-qSpeed3",
                "-fullReadOnly",
                "/work/a.txt",
            ]
        );
        let Request::Open {
            paths,
            line,
            language,
            new_window,
            params,
            ..
        } = parsed(&given)
        else {
            panic!("open")
        };
        assert_eq!(paths, vec![PathBuf::from("/work/a.txt")]);
        assert_eq!((line, language, new_window), (None, None, true));
        assert_eq!(params, Params::default());
        assert_eq!(
            launch(&["-settingsDir=/abs", "-qf=\"/q f\""]).args,
            ["-settingsDir=/abs", "-qf=/q f"]
        );
    }

    /// `-settingsDir=` and `-qf=` take their quotes as the app does (`winmain.cpp:316-319,
    /// 772-775`): a lone `"` is both ends and leaves nothing, which the started app ignores.
    #[test]
    fn a_lone_quote_path_is_empty_as_the_app_reads_it() {
        assert_eq!(
            launch(&["-settingsDir=\"", "-qf=\""]).args,
            ["-settingsDir=", "-qf="]
        );
        assert_eq!(
            launch(&["-settingsDir=\"half"]).args,
            ["-settingsDir=/work/\"half"]
        );
    }

    /// The app and the CLI ship together: an open request names every field.
    #[test]
    fn an_open_request_names_its_params() {
        let open = r#"{"cmd":"open","paths":[],"line":null,"column":null,"language":null,
            "read_only":false,"new_window":false,"wait":false,"no_session":false}"#;
        assert!(serde_json::from_str::<Request>(open).is_err());
        let params = r#"{"position":null,"plugin_message":null,"recursive":false}"#;
        assert!(serde_json::from_str::<Params>(params).is_err());
    }

    /// The app and the CLI ship together: a reply names its documents, even none.
    #[test]
    fn a_reply_names_its_documents() {
        assert!(serde_json::from_str::<Reply>(r#"{"error":null,"text":null}"#).is_err());
        let reply: Reply =
            serde_json::from_str(r#"{"error":null,"documents":[],"text":null}"#).expect("a reply");
        assert_eq!(reply, Reply::default());
    }

    #[test]
    fn open_takes_a_line_and_column_apart_and_wait_waits() {
        assert_eq!(
            parsed(&["wait", "-n", "4", "-c", "2", "x"]),
            Request::Open {
                paths: vec!["/work/x".into()],
                line: Some(4),
                column: Some(2),
                language: None,
                read_only: false,
                new_window: false,
                wait: true,
                no_session: false,
                params: Default::default(),
            }
        );
    }

    /// The app and window flags (`winmain.cpp:722-763`): `-p` goes to the running app with the
    /// files (`CmdLineParamsDTO`, `Parameters.h:222-258`); the instance-only ones are no `-n` or
    /// `-l` and do nothing there; exporting or printing is refused, as Notepad++ never sends it to
    /// a running instance (`winmain.cpp:823-828`).
    #[test]
    fn app_flags_reach_a_running_app_as_notepad_plus_plus_hands_them_over() {
        let Request::Open {
            paths,
            line,
            language,
            params,
            ..
        } = parsed(&[
            "-noPlugin",
            "-notabbar",
            "-loadingTime",
            "-alwaysOnTop",
            "-systemtray",
            "-titleAdd=x",
            "-x10",
            "-y10",
            "-Lfr",
            "-p17",
            "a",
        ])
        else {
            panic!("open")
        };
        assert_eq!(paths, vec![PathBuf::from("/work/a")]);
        assert_eq!((line, language), (None, None));
        assert_eq!(params.position, Some(17));
        let Request::Open { paths, params, .. } =
            parsed(&["-pluginMessage=\"A=1;B=2\"", "-pluginMessage=no"])
        else {
            panic!("open")
        };
        assert_eq!(
            (paths.len(), params.plugin_message.as_deref()),
            (0, Some("A=1;B=2"))
        );
        assert!(parse(&args(&["-px", "a"]), Path::new("/w")).is_err());
        for flag in ["-quickPrint", "-export=functionList"] {
            let refused = parse(&args(&[flag, "a"]), Path::new("/w")).expect_err(flag);
            assert!(refused.contains(flag), "{refused}");
        }
    }

    #[test]
    fn a_double_dash_ends_switches_and_unknown_flags_are_ignored() {
        let Request::Open { paths, .. } = parsed(&["-zzz", "--", "-ro"]) else {
            panic!("open")
        };
        assert_eq!(paths, vec![PathBuf::from("/work/-ro")]);
    }

    /// A flag whose letter is no ASCII one is unknown, as `getParamVal` compares one character
    /// (`winmain.cpp:229-243`): ignored, never a panic on a split inside the character.
    #[test]
    fn a_multibyte_flag_is_unknown_and_ignored() {
        let Request::Open {
            paths,
            line,
            language,
            ..
        } = parsed(&["-é", "-ñ12", "-日本語", "-", "é", "a.txt"])
        else {
            panic!("open")
        };
        let files = ["/work/-", "/work/é", "/work/a.txt"].map(PathBuf::from);
        assert_eq!(paths, files);
        assert_eq!((line, language), (None, None));
        assert!(parse(&args(&["-né"]), Path::new("/work")).is_err());
        assert!(parse(&args(&["-n", "é"]), Path::new("/work")).is_err());
        let Request::Open { language, .. } = parsed(&["-lé"]) else {
            panic!("open")
        };
        assert_eq!(language.as_deref(), Some("é"));
    }

    #[test]
    fn the_other_commands_parse_and_bad_input_is_refused() {
        assert_eq!(parsed(&["list"]), Request::List);
        assert_eq!(
            parsed(&["goto", "7", "2"]),
            Request::Goto {
                line: 7,
                column: Some(2)
            }
        );
        assert_eq!(
            parsed(&["run", "IDM_EDIT_UPPERCASE"]),
            Request::Run {
                command: "IDM_EDIT_UPPERCASE".into()
            }
        );
        assert_eq!(
            parsed(&["text", "f"]),
            Request::Text {
                path: "/work/f".into()
            }
        );
        let cwd = Path::new("/");
        for bad in [
            &["goto"][..],
            &["goto", "x"],
            &["goto", "1", "2", "3"],
            &["run"],
            &["text"],
            &["list", "x"],
            &["wait"],
            &["a", "-nx"],
            &["a", "-n"],
        ] {
            assert!(parse(&args(bad), cwd).is_err(), "{bad:?} is refused");
        }
        assert_eq!(parse(&[], cwd), Ok(Parsed::Help));
    }

    #[test]
    fn the_default_socket_is_in_the_per_user_temp_folder() {
        let path = socket_path().expect("a socket path");
        if std::env::var_os(SOCKET_ENV).is_none() {
            assert!(path.starts_with("/var/folders") || path.starts_with("/private/var/folders"));
            assert!(path.ends_with(SOCKET_NAME));
            open_folder(path.parent().expect("a folder")).expect("the per-user temp folder passes");
        }
    }

    #[test]
    fn a_request_round_trips_over_a_0600_socket() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let listener = bind(&path).expect("bind");
        let mode = std::fs::metadata(&path)
            .expect("socket")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "only the user may connect");
        let server = std::thread::spawn(move || {
            let mut seen = None;
            serve(listener, |incoming| {
                seen = Some(incoming.request.clone());
                incoming.reply(&Reply {
                    text: Some("hi".into()),
                    ..Reply::default()
                });
            });
            seen
        });
        let stream = UnixStream::connect(&path).expect("connect");
        let reply = call(stream, &Request::List).expect("reply");
        assert_eq!(reply.text.as_deref(), Some("hi"));
        drop(server);
    }

    #[test]
    fn a_running_app_keeps_its_socket_and_a_stale_one_is_replaced() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let live = bind(&path).expect("bind");
        assert_eq!(
            bind(&path).expect_err("in use").kind(),
            io::ErrorKind::AddrInUse
        );
        drop(live);
        bind(&path).expect("a stale socket is replaced");
    }

    #[test]
    fn a_second_binder_waits_until_the_first_has_started_listening() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let directory = std::fs::File::open(folder.path()).expect("the private directory");
        directory
            .lock()
            .expect("the first binder owns the directory");
        let (attempting_tx, attempting_rx) = std::sync::mpsc::channel();
        let (answer_tx, answer_rx) = std::sync::mpsc::channel();
        let second = path.clone();
        let worker = std::thread::spawn(move || {
            attempting_tx.send(()).expect("report the attempt");
            answer_tx
                .send(bind(&second))
                .expect("report the bind result");
        });
        attempting_rx.recv().expect("the second binder started");
        let early = answer_rx.recv_timeout(Duration::from_secs(1));
        let first = UnixListener::bind(&path);
        drop(directory);
        worker.join().expect("binder stopped");
        assert!(matches!(
            early,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        let _first = first.expect("the first listener has its socket");
        let error = answer_rx
            .recv()
            .expect("bind result")
            .expect_err("socket occupied");
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn a_line_that_is_no_request_is_refused() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let listener = bind(&path).expect("bind");
        std::thread::spawn(move || serve(listener, |_| panic!("no request reaches the app")));
        let mut stream = UnixStream::connect(&path).expect("connect");
        stream.write_all(b"{\"cmd\":\"rm\"}\n").expect("write");
        let mut answer = String::new();
        BufReader::new(&stream)
            .read_line(&mut answer)
            .expect("read");
        let reply: Reply = serde_json::from_str(&answer).expect("a reply");
        assert!(reply.error.is_some());
    }

    #[test]
    fn a_peer_of_this_user_passes_the_owner_check() {
        let (a, b) = UnixStream::pair().expect("pair");
        check_peer(&a).expect("same user");
        check_peer(&b).expect("same user");
    }

    #[test]
    fn a_socket_path_that_cannot_work_does_not_start_the_app() {
        let long = PathBuf::from(format!("/tmp/{}/s.sock", "x".repeat(120)));
        let error =
            connect_or_start(&long, || panic!("not started"), Duration::ZERO).expect_err("refused");
        assert_ne!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn nothing_answering_starts_the_app_and_waits_for_its_socket() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let mut started = false;
        let server_path = path.clone();
        let stream = connect_or_start(
            &path,
            || {
                started = true;
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(200));
                    let listener = bind(&server_path).expect("bind");
                    serve(listener, |incoming| incoming.reply(&Reply::default()));
                });
                Ok(())
            },
            Duration::from_secs(10),
        )
        .expect("connected");
        assert!(started);
        call(stream, &Request::List).expect("reply");
        // A second call finds the app and does not start another.
        connect_or_start(&path, || panic!("not started twice"), Duration::ZERO).expect("connected");
    }

    /// A folder only this user can enter, as the per-user temp folder is.
    fn private_folder() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))
            .expect("chmod");
        folder
    }

    /// A regular file at the socket path is not Tessera's: it is named and kept.
    #[test]
    fn a_regular_file_at_the_socket_path_is_refused_and_kept() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        std::fs::write(&path, b"keep").expect("file");
        let error = bind(&path).expect_err("refused");
        assert!(error.to_string().contains("regular file"), "{error}");
        assert_eq!(std::fs::read(&path).expect("kept"), b"keep");
    }

    /// A link at the socket path is refused: neither it nor its target is touched.
    #[test]
    fn a_link_at_the_socket_path_is_refused_and_its_target_untouched() {
        let folder = private_folder();
        let target = folder.path().join("target");
        std::fs::write(&target, b"keep").expect("target");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let path = folder.path().join("s.sock");
        std::os::unix::fs::symlink(&target, &path).expect("link");
        let error = bind(&path).expect_err("refused");
        assert!(error.to_string().contains("link"), "{error}");
        assert!(std::fs::symlink_metadata(&path).expect("kept").is_symlink());
        let mode = std::fs::metadata(&target)
            .expect("target")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o644);
    }

    /// The socket's folder must be this user's, mode 0700 and no link, or nothing is bound.
    #[test]
    fn a_socket_folder_others_can_enter_or_a_linked_one_is_refused() {
        let folder = private_folder();
        let open = folder.path().join("open");
        std::fs::create_dir(&open).expect("folder");
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let error = bind(&open.join("s.sock")).expect_err("refused");
        assert!(error.to_string().contains("0700"), "{error}");
        assert!(!open.join("s.sock").exists());

        let linked = folder.path().join("linked");
        std::os::unix::fs::symlink(folder.path(), &linked).expect("link");
        let error = bind(&linked.join("s.sock")).expect_err("refused");
        assert!(error.to_string().contains("link"), "{error}");
        assert!(!folder.path().join("s.sock").exists());
    }

    /// A client that never reads a large reply cannot hold the caller (the app's UI task):
    /// `reply` returns at once, and the client is dropped after the write timeout.
    #[test]
    fn a_client_that_never_reads_does_not_block_the_reply() {
        let (client, server) = UnixStream::pair().expect("pair");
        let incoming = Incoming {
            request: Request::List,
            stream: server,
            writers: Arc::default(),
        };
        let size = 16 << 20;
        let big = Reply {
            text: Some("x".repeat(size)),
            ..Reply::default()
        };
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            incoming.reply(&big);
            let _ = done_tx.send(());
        });
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("reply returned without the client reading");
        std::thread::sleep(REPLY_TIMEOUT + Duration::from_secs(1));
        let mut got = Vec::new();
        io::Read::read_to_end(&mut &client, &mut got).expect("read to the drop");
        assert!(got.len() < size, "the client was dropped mid-reply");
    }

    /// A stale socket is removed from the folder that was checked, by its descriptor: a folder
    /// swapped in under the same path between the check and the removal keeps its entry.
    #[test]
    fn a_folder_swapped_in_after_the_check_keeps_its_entry() {
        let root = private_folder();
        let folder = root.path().join("sock");
        std::fs::create_dir(&folder).expect("folder");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        let path = folder.join("s.sock");
        drop(bind(&path).expect("bind"));
        let moved = root.path().join("moved");
        let _ = bind_with(&path, |_| {
            std::fs::rename(&folder, &moved).expect("move the checked folder away");
            std::fs::create_dir(&folder).expect("a folder in its place");
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("chmod");
            std::fs::write(&path, b"keep").expect("an entry in it");
            false
        });
        assert_eq!(std::fs::read(&path).expect("kept"), b"keep");
        assert!(
            std::fs::symlink_metadata(moved.join("s.sock")).is_err(),
            "the checked stale socket is the one removed"
        );
    }

    /// Replies are written by at most [`MAX_REPLY_WRITERS`] threads per listener: with that many
    /// clients not reading, the next client is dropped unanswered at once.
    #[test]
    fn reply_writers_are_capped() {
        let writers = Arc::new(AtomicUsize::new(0));
        let big = Reply {
            text: Some("x".repeat(1 << 20)),
            ..Reply::default()
        };
        let mut stalled = Vec::new();
        for _ in 0..MAX_REPLY_WRITERS {
            let (client, server) = UnixStream::pair().expect("pair");
            Incoming {
                request: Request::List,
                stream: server,
                writers: Arc::clone(&writers),
            }
            .reply(&big);
            stalled.push(client);
        }
        let (client, server) = UnixStream::pair().expect("pair");
        Incoming {
            request: Request::List,
            stream: server,
            writers: Arc::clone(&writers),
        }
        .reply(&Reply::default());
        let mut got = Vec::new();
        io::Read::read_to_end(&mut &client, &mut got).expect("dropped, not left waiting");
        assert!(got.is_empty(), "the client over the cap gets no reply");
        drop(stalled);
    }

    /// MAC-06: `tessera -` reads standard input; `-` with anything after it is refused, and a
    /// `-` among files is still a file named `-`.
    #[test]
    fn a_lone_dash_reads_standard_input() {
        let cwd = Path::new("/work");
        assert_eq!(parse(&args(&["-"]), cwd), Ok(Parsed::Stdin));
        assert!(parse(&args(&["-", "a.txt"]), cwd).is_err());
        let Request::Open { paths, .. } = parsed(&["open", "-"]) else {
            panic!("open - opens a file");
        };
        assert_eq!(paths, vec![PathBuf::from("/work/-")]);
    }

    /// Standard input up to the cap is read whole; one byte more is refused with the cap named,
    /// rather than opened in part.
    #[test]
    fn standard_input_past_the_cap_is_refused() {
        let at_cap = read_stdin(io::repeat(b'a').take(MAX_STDIN as u64)).expect("at the cap");
        assert_eq!(at_cap.len(), MAX_STDIN);
        let error = read_stdin(io::repeat(b'a').take(MAX_STDIN as u64 + 1)).expect_err("past it");
        assert!(error.contains("8 MiB"), "{error}");
        assert_eq!(
            read_stdin(&b"\xff\xfeh\0i\0"[..]).expect("bytes"),
            b"\xff\xfeh\0i\0"
        );
    }

    /// A full-size standard input reaches the app over the socket byte for byte.
    #[test]
    fn standard_input_at_the_cap_reaches_the_app() {
        let folder = private_folder();
        let path = folder.path().join("s.sock");
        let listener = bind(&path).expect("bind");
        let bytes: Vec<u8> = (0..MAX_STDIN).map(|i| (i % 251) as u8).collect();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            serve(listener, |incoming| {
                seen_tx.send(incoming.request.clone()).ok();
                incoming.reply(&Reply::default());
            })
        });
        let stream = UnixStream::connect(&path).expect("connect");
        let request = Request::Untitled {
            bytes: bytes.clone(),
        };
        let reply = call(stream, &request).expect("reply");
        assert_eq!(reply.error, None);
        assert_eq!(seen_rx.recv().expect("seen"), request);
    }

    /// `tessera.1`, shipped in the bundle by `build.sh`, documents every command and flag the
    /// usage names, and mandoc finds nothing to warn about in it.
    #[test]
    fn the_man_page_covers_the_usage_and_lints_clean() {
        let page = include_str!("../tessera.1");
        for command in [
            "open", "wait", "list", "goto", "run", "text", "diff", "find", "results", "-",
        ] {
            assert!(
                page.lines().any(|line| line == format!(".Cm {command}")
                    || line.starts_with(&format!(".It Cm {command}"))),
                "{command} is documented"
            );
            assert!(USAGE.contains(command), "{command} is in the usage");
        }
        for flag in ["n", "c", "l", "ro", "multiInst", "nosession"] {
            assert!(
                page.contains(&format!("Fl {flag}")),
                "-{flag} is documented"
            );
            assert!(USAGE.contains(&format!("-{flag}")));
        }
        let mandoc = Path::new("/usr/bin/mandoc");
        if mandoc.exists() {
            let lint = std::process::Command::new(mandoc)
                .args(["-T", "lint", "-W", "warning"])
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tessera.1"))
                .output()
                .expect("mandoc runs");
            assert!(
                lint.status.success(),
                "{}",
                String::from_utf8_lossy(&lint.stdout)
            );
        }
    }

    #[test]
    fn escape_list_name_neutralizes_control_and_format_chars() {
        assert_eq!(escape_list_name("plain.txt"), "plain.txt");
        assert_eq!(escape_list_name("a\nb\rc\x1b[31m"), "a\\nb\\rc\\u{1b}[31m");
        assert_eq!(escape_list_name("bidi\u{202e}txt"), "bidi\\u{202e}txt");
        assert_eq!(escape_list_name("back\\slash"), "back\\\\slash");
    }

    #[test]
    fn read_line_by_enforces_overall_deadline_across_slow_chunks() {
        let (mut writer, reader) = UnixStream::pair().expect("pair");
        let handle = std::thread::spawn(move || {
            for _ in 0..10 {
                if writer.write_all(b"a").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        let err = read_line_by(&reader, 1024, Instant::now() + Duration::from_millis(120))
            .expect_err("slow trickle must hit overall deadline");
        assert!(
            matches!(
                err.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ),
            "unexpected error kind: {:?}",
            err.kind()
        );
        drop(reader);
        let _ = handle.join();
    }

    #[test]
    fn parse_find_and_collect_hits_across_eols() {
        let cwd = Path::new("/work");
        let dir = private_folder();
        let file = dir.path().join("sample.txt");
        std::fs::write(&file, "alpha 1\rbeta 2\ralpha 3\r\nALPHA 4\n").expect("write");
        let Parsed::LocalFind(find) = parse(
            &args(&["find", "-g", "-n", r"alpha \d", &file.to_string_lossy()]),
            cwd,
        )
        .expect("parse find") else {
            panic!("expected LocalFind");
        };
        let hits = collect_local_find_hits(&find).expect("local find hits");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].line, 1);
        assert_eq!(hits[0].message, "alpha 1");
        assert_eq!(hits[1].line, 3);
        assert_eq!(hits[1].message, "alpha 3");
    }
}
