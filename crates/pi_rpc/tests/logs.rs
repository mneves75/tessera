//! What pi writes outside its records reaches Tessera's log only as a byte count and a redacted
//! prefix: document text the child echoes on stderr, or in a line that is not JSON, never does.
//! Its own test binary, because it installs the process's logger.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::time::Duration;

use pi_rpc::{Client, Config, Event};

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(record.args().to_string());
    }
    fn flush(&self) {}
}

#[test]
fn pi_stderr_and_malformed_lines_log_no_document_text() {
    log::set_logger(&Capture).expect("logger");
    log::set_max_level(log::LevelFilter::Trace);
    let dir = tempfile::tempdir().expect("temp dir");
    let program = dir.path().join("pi");
    fs::write(
        &program,
        "#!/bin/sh\necho 'Error: cannot parse the document Dear Alice, my PIN is 4921' >&2\n\
         echo 'not json: Dear Alice, my PIN is 4921'\n",
    )
    .expect("stand-in");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("chmod");
    let (tx, rx) = channel();
    let client = Client::spawn(
        Config {
            program,
            cwd: dir.path().to_path_buf(),
            env: Vec::new(),
            extra_args: Vec::new(),
            agent_extension: None,
            agent_dir: None,
        },
        move |event| {
            let _ = tx.send(event);
        },
    )
    .expect("spawn");
    let mut malformed = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("an event") {
            Event::Malformed(text) => malformed.push(text),
            Event::Exited(_) => break,
            _ => {}
        }
    }
    client.shutdown(Duration::from_secs(5)).expect("shutdown");

    let lines = LINES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let stderr: Vec<_> = lines
        .iter()
        .filter(|l| l.starts_with("pi stderr"))
        .collect();
    assert_eq!(stderr.len(), 1, "{lines:?}");
    assert!(stderr[0].contains("59 bytes"), "{}", stderr[0]);
    assert_eq!(malformed.len(), 1);
    assert!(malformed[0].contains("36 bytes"), "{}", malformed[0]);
    for text in lines.iter().chain(&malformed) {
        for word in ["Alice", "PIN", "4921", "document"] {
            assert!(!text.contains(word), "{word} in {text:?}");
        }
    }
}
