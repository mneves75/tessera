//! Tessera's sample plugin (docs/spec/10-plugins.md): `tessera-plugin/1` on stdin and stdout.
//! Uppercase replaces the selection with its upper case; Count shows how many notifications
//! arrived; Hang never answers, so the host's deadline can be seen killing it. A `messageProc`
//! `{"call": method, "params": …}` relays one host call and answers its result.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

struct Plugin {
    lines: io::Lines<io::StdinLock<'static>>,
    out: io::Stdout,
    notifications: Vec<String>,
    /// Each notification's `path`, in the same order (null when it carries none).
    paths: Vec<Value>,
    queued: VecDeque<Value>,
    next_call: u64,
}

impl Plugin {
    fn send(&mut self, record: &Value) {
        let mut out = self.out.lock();
        // The host closing the pipe ends the plugin at its next read.
        writeln!(out, "{record}").and_then(|()| out.flush()).ok();
    }

    fn next(&mut self) -> Option<Value> {
        if let Some(record) = self.queued.pop_front() {
            return Some(record);
        }
        loop {
            let line = self.lines.next()?.ok()?;
            if let Ok(record) = serde_json::from_str::<Value>(&line) {
                return Some(record);
            }
        }
    }

    /// Calls the host and waits for its answer; notifications that arrive meanwhile are counted,
    /// requests are kept for later.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_call += 1;
        let id = format!("upper-{}", self.next_call);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let record = self.next().ok_or("the host went away")?;
            if record["id"] == json!(id) && record.get("method").is_none() {
                return match record.get("error") {
                    Some(error) => Err(error["message"].as_str().unwrap_or("error").to_owned()),
                    None => Ok(record["result"].clone()),
                };
            }
            if record["method"] == "beNotified" {
                self.notified(&record);
            } else {
                self.queued.push_back(record);
            }
        }
    }

    fn notified(&mut self, record: &Value) {
        let name = record["params"]["name"].as_str().unwrap_or("?").to_owned();
        self.notifications.push(name);
        self.paths.push(record["params"]["path"].clone());
    }

    fn uppercase(&mut self) -> Result<Value, String> {
        let text = self.call("getText", json!({}))?;
        let selection = self.call("getSelection", json!({}))?;
        let text = text.as_str().ok_or("no text")?;
        let start = selection["start"].as_u64().ok_or("no selection")? as usize;
        let end = selection["end"].as_u64().ok_or("no selection")? as usize;
        let selected = text
            .get(start..end)
            .ok_or("the selection is not in the text")?;
        self.call("replaceSelection", json!({"text": selected.to_uppercase()}))
    }

    fn answer(&mut self, request: &Value) -> Option<Result<Value, String>> {
        let method = request["method"].as_str().unwrap_or_default();
        Some(match method {
            "initialize" => Ok(json!({"protocol": "tessera-plugin/1"})),
            "getName" => Ok(json!({"name": "Upper"})),
            "getFuncsArray" => Ok(json!({"items": [
                {"name": "Uppercase", "shortcut": {"ctrl": true, "shift": true, "key": "J"}},
                {"separator": true},
                {"name": "Count Notifications"},
                {"name": "Hang"},
            ]})),
            "runCommand" => match request["params"]["index"].as_u64() {
                Some(0) => self.uppercase(),
                Some(2) => {
                    let text = format!("{} notifications", self.notifications.len());
                    self.call("showMessage", json!({"title": "Upper", "text": text}))
                }
                Some(3) => loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                },
                _ => Err("no such command".to_owned()),
            },
            // `{"call": method, "params": …}` makes that host call and answers what the host
            // said, so a test can drive the host API through a real plugin.
            "messageProc" => match request["params"]["message"]["call"].as_str() {
                Some(method) => {
                    let params = request["params"]["message"]["params"].clone();
                    Ok(match self.call(method, params) {
                        Ok(result) => json!({"ok": result}),
                        Err(error) => json!({"error": error}),
                    })
                }
                None => Ok(json!({"notifications": self.notifications, "paths": self.paths})),
            },
            _ => Err(format!("unknown method {method}")),
        })
    }
}

fn main() {
    let mut plugin = Plugin {
        lines: io::stdin().lock().lines(),
        out: io::stdout(),
        notifications: Vec::new(),
        paths: Vec::new(),
        queued: VecDeque::new(),
        next_call: 0,
    };
    while let Some(record) = plugin.next() {
        if record["method"] == "beNotified" {
            plugin.notified(&record);
            continue;
        }
        let Some(id) = record.get("id").cloned() else {
            continue;
        };
        let Some(answer) = plugin.answer(&record) else {
            continue;
        };
        let reply = match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(message) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": message}})
            }
        };
        plugin.send(&reply);
    }
}
