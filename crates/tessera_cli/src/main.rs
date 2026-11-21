//! `tessera-cli`, installed as `tessera`: hands requests to the running app (ADR 0021).

use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use tessera_cli::{Launch, Parsed, Request, USAGE};

/// How long a start of the app may take before its socket answers.
const START_LIMIT: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let (request, launch) = match tessera_cli::parse(&args, &cwd) {
        Ok(Parsed::Request(request, launch)) => (request, launch),
        Ok(Parsed::Stdin) => match tessera_cli::read_stdin(std::io::stdin().lock()) {
            Ok(bytes) => (Request::Untitled { bytes }, Launch::default()),
            Err(error) => {
                eprintln!("tessera: {error}");
                return ExitCode::FAILURE;
            }
        },
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("tessera: {error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    // An app this CLI starts opens the request's files from its own command line, so the CLI
    // then only waits on that launch (`tessera_cli::after_start`).
    let mut started = false;
    let result = tessera_cli::socket_path()
        .and_then(|path| {
            let start = || {
                started = true;
                start_app(launch)
            };
            tessera_cli::connect_or_start(&path, start, START_LIMIT)
        })
        .and_then(|stream| {
            tessera_cli::call(stream, &tessera_cli::after_start(request.clone(), started))
        });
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

/// Starts the app as [`tessera_cli::start_command`] says, detached from this terminal.
fn start_app(launch: Launch) -> std::io::Result<()> {
    let me = std::env::current_exe()?;
    let mut command = tessera_cli::start_command(launch, &me, std::env::var_os("TESSERA_APP"));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(drop)
}
