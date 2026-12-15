//! `tessera-cli`, installed as `tessera`: hands requests to the running app (ADR 0021).

use std::io::IsTerminal as _;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use tessera_cli::{Launch, Parsed, Request, USAGE, escape_list_name, escape_terminal_text};

/// How long a start of the app may take before its socket answers.
const START_LIMIT: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    let mut args = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(s) => args.push(s),
            Err(bad) => {
                eprintln!(
                    "tessera: non-UTF-8 argument: {}",
                    escape_list_name(&bad.to_string_lossy())
                );
                return ExitCode::from(2);
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let (mut request, mut launch) = match tessera_cli::parse(&args, &cwd) {
        Ok(Parsed::Request(request, launch)) => (request, launch),
        Ok(Parsed::Stdin) => match tessera_cli::read_stdin(std::io::stdin().lock()) {
            Ok(bytes) => (Request::Untitled { bytes }, Launch::default()),
            Err(error) => {
                eprintln!("tessera: {}", escape_list_name(&error.to_string()));
                return ExitCode::FAILURE;
            }
        },
        Ok(Parsed::Results { title, pattern }) => {
            match tessera_cli::read_stdin(std::io::stdin().lock()) {
                Ok(bytes) => (
                    Request::Results {
                        title,
                        pattern,
                        cwd: Some(cwd.clone()),
                        bytes,
                    },
                    Launch::default(),
                ),
                Err(error) => {
                    eprintln!("tessera: {}", escape_list_name(&error.to_string()));
                    return ExitCode::FAILURE;
                }
            }
        }
        Ok(Parsed::LocalFind(find)) => {
            match tessera_cli::run_local_find(&find, std::io::stdout().lock()) {
                Ok(0) => return ExitCode::FAILURE,
                Ok(_) => return ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("tessera: {}", escape_list_name(&error.to_string()));
                    return ExitCode::from(2);
                }
            }
        }
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("tessera: {}\n{USAGE}", escape_list_name(&error.to_string()));
            return ExitCode::from(2);
        }
    };
    let result = tessera_cli::socket_path()
        .and_then(|path| {
            let start = || {
                tessera_cli::mark_startup(&mut request, &mut launch);
                start_app(launch)
            };
            tessera_cli::connect_or_start(&path, start, START_LIMIT)
        })
        .and_then(|stream| tessera_cli::call(stream, &request));
    match result {
        Ok(reply) => {
            if let Some(error) = reply.error {
                eprintln!("tessera: {}", escape_list_name(&error.to_string()));
                return ExitCode::FAILURE;
            }
            for document in reply.documents {
                let mark = if document.dirty { "*" } else { "" };
                println!("{}{mark}", escape_list_name(&document.name));
            }
            if let (Request::Text { .. }, Some(text)) = (&request, reply.text) {
                if std::io::stdout().is_terminal() {
                    print!("{}", escape_terminal_text(&text));
                } else {
                    print!("{text}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "tessera: could not reach Tessera: {}",
                escape_list_name(&error.to_string())
            );
            ExitCode::FAILURE
        }
    }
}

/// Starts the app as [`tessera_cli::checked_start_command`] says, detached from this terminal.
fn start_app(launch: Launch) -> std::io::Result<()> {
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg.to_string_lossy().starts_with(tessera_cli::STARTUP_ARG))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing to start Tessera from a startup invocation",
        ));
    }
    let me = std::fs::canonicalize(std::env::current_exe()?)?;
    let mut command =
        tessera_cli::checked_start_command(launch, &me, std::env::var_os("TESSERA_APP"))?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(drop)
}
