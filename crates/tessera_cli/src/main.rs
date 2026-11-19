//! `tessera-cli`, installed as `tessera`: hands requests to the running app (ADR 0021).

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use tessera_cli::{Parsed, Request, USAGE};

/// How long a start of the app may take before its socket answers.
const START_LIMIT: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let request = match tessera_cli::parse(&args, &cwd) {
        Ok(Parsed::Request(request)) => request,
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("tessera: {error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = tessera_cli::socket_path()
        .and_then(|path| tessera_cli::connect_or_start(&path, start_app, START_LIMIT))
        .and_then(|stream| tessera_cli::call(stream, &request));
    match result {
        Ok(reply) => {
            if let Some(error) = reply.error {
                eprintln!("tessera: {error}");
                return ExitCode::FAILURE;
            }
            for document in reply.documents {
                let mark = if document.dirty { "*" } else { "" };
                println!("{}{mark}", document.name);
            }
            if let (Request::Text { .. }, Some(text)) = (&request, reply.text) {
                print!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("tessera: could not reach Tessera: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Starts the app: `TESSERA_APP`, else the bundle this tool sits in (through `open`, so Launch
/// Services owns it), else the `tessera` binary beside it.
fn start_app() -> std::io::Result<()> {
    let me = std::env::current_exe()?;
    let mut command = match std::env::var_os("TESSERA_APP") {
        Some(app) => Command::new(app),
        None => match me
            .ancestors()
            .find(|a| a.extension().is_some_and(|e| e == "app"))
        {
            Some(bundle) => {
                let mut open = Command::new("/usr/bin/open");
                open.arg("-g").arg("-a").arg(bundle);
                open
            }
            None => Command::new(me.parent().unwrap_or(Path::new(".")).join("tessera")),
        },
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(drop)
}
