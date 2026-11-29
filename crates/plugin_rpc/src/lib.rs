//! Tessera's plugin protocol, `tessera-plugin/1` ([ADR 0020], docs/spec/10-plugins.md).
//!
//! A plugin is an executable in `<settings>/plugins/<name>/` with a `plugin.toml`. Tessera starts
//! it under a deny-default Seatbelt profile and exchanges JSON-RPC 2.0 records, one per line, on
//! its stdin and stdout. No Zed, no GPUI: futures resolve on any executor.
//!
//! [ADR 0020]: ../../../docs/adr/0020-out-of-process-plugins.md

mod client;
pub mod folder;
mod spawn;

pub use client::{
    Config, Exit, HOLD_MAX, Hold, Plugin, Responder, SANDBOX_EXEC, SYSTEM_ROOTS, in_system_roots,
};
pub use spawn::only_leader_remains;

use serde_json::{Value, json};

/// The protocol version both sides name in the handshake.
pub const PROTOCOL: &str = "tessera-plugin/1";
/// The largest record either side accepts, LF excluded.
pub const MAX_RECORD: usize = 4 * 1024 * 1024;
/// The most menu items a plugin may declare.
pub const MAX_ITEMS: usize = 1000;
/// The most host calls a plugin may have unanswered at once.
pub const MAX_CALLS: usize = 64;
/// `menuItemSize` less its NUL (`PluginInterface.h:51`): a menu label's byte limit.
pub const ITEM_NAME_MAX: usize = 63;

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("could not start the plugin: {0}")]
    Spawn(String),
    #[error("{SANDBOX_EXEC} is missing, so no plugin can start sandboxed")]
    NoSandbox,
    #[error("the plugin has stopped")]
    Closed,
    #[error("the plugin was stopped: {0}")]
    Killed(String),
    #[error("the plugin answered with an error {code}: {message}")]
    Remote { code: i64, message: String },
    #[error("the plugin broke the protocol: {0}")]
    Protocol(String),
    #[error("the record is over {MAX_RECORD} bytes")]
    TooBig,
}

/// A Notepad++ notification Tessera sends (`Notepad_plus_msgs.h:1092-1138`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    Ready,
    FileOpened(String),
    FileBeforeSave(String),
    FileSaved(String),
    BufferActivated(Option<String>),
    Shutdown,
    /// `-pluginMessage=`'s text (`NPPN_CMDLINEPLUGINMSG`, `Notepad_plus_msgs.h:1240-1256`).
    CmdLinePluginMsg(String),
}

impl Notification {
    /// The NPPN name and number (`NPPN_FIRST` is 1000).
    pub fn code(&self) -> (&'static str, u32) {
        match self {
            Notification::Ready => ("NPPN_READY", 1001),
            Notification::FileOpened(_) => ("NPPN_FILEOPENED", 1004),
            Notification::FileBeforeSave(_) => ("NPPN_FILEBEFORESAVE", 1007),
            Notification::FileSaved(_) => ("NPPN_FILESAVED", 1008),
            Notification::Shutdown => ("NPPN_SHUTDOWN", 1009),
            Notification::BufferActivated(_) => ("NPPN_BUFFERACTIVATED", 1010),
            Notification::CmdLinePluginMsg(_) => ("NPPN_CMDLINEPLUGINMSG", 1028),
        }
    }

    fn params(&self) -> Value {
        let (name, code) = self.code();
        let path = match self {
            Notification::FileOpened(path)
            | Notification::FileBeforeSave(path)
            | Notification::FileSaved(path) => Some(path.clone()),
            Notification::BufferActivated(path) => path.clone(),
            Notification::Ready | Notification::Shutdown | Notification::CmdLinePluginMsg(_) => {
                None
            }
        };
        match self {
            Notification::CmdLinePluginMsg(message) => {
                json!({"name": name, "code": code, "path": path, "message": message})
            }
            _ => json!({"name": name, "code": code, "path": path}),
        }
    }
}

/// A key a menu item asks for (`ShortcutKey`, `PluginInterface.h:43-49`); `key` is one letter or
/// digit, upper case, or `F1`–`F24`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// One entry of `getFuncsArray` (`FuncItem`, `PluginInterface.h:53-60`): a null `_pFunc` is a
/// separator (`PluginsManager.cpp:582-586`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FuncItem {
    Separator,
    Command {
        name: String,
        shortcut: Option<Shortcut>,
        checked: bool,
    },
}

/// What a started plugin declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub name: String,
    pub items: Vec<FuncItem>,
}

/// A call the plugin makes to Tessera: the NPPM and Scintilla subset of 10-plugins.md. Text
/// offsets are bytes of the document as Notepad++ holds it (its own line endings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCall {
    /// `NPPM_GETFULLCURRENTPATH`.
    GetCurrentPath,
    /// `SCI_GETTEXT`.
    GetText,
    /// `SCI_GETSELECTIONSTART` and `SCI_GETSELECTIONEND`.
    GetSelection,
    /// `SCI_SETSEL`.
    SetSelection { start: usize, end: usize },
    /// `SCI_REPLACESEL`, one undo step.
    ReplaceSelection { text: String },
    /// `NPPM_DOOPEN`.
    OpenFile { path: String },
    /// `NPPM_MENUCOMMAND`.
    MenuCommand { id: u32 },
    /// A message box (`::MessageBox`, which plugins call themselves).
    ShowMessage { title: String, text: String },
}

/// JSON-RPC's "method not found" and "invalid params".
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

impl HostCall {
    fn parse(method: &str, params: &Value) -> Result<HostCall, (i64, String)> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or((INVALID_PARAMS, format!("{method} needs a string {key:?}")))
        };
        let number = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_u64)
                .ok_or((INVALID_PARAMS, format!("{method} needs a number {key:?}")))
        };
        Ok(match method {
            "getCurrentPath" => HostCall::GetCurrentPath,
            "getText" => HostCall::GetText,
            "getSelection" => HostCall::GetSelection,
            "setSelection" => HostCall::SetSelection {
                start: number("start")? as usize,
                end: number("end")? as usize,
            },
            "replaceSelection" => HostCall::ReplaceSelection {
                text: text("text")?,
            },
            "openFile" => HostCall::OpenFile {
                path: text("path")?,
            },
            "menuCommand" => HostCall::MenuCommand {
                id: u32::try_from(number("id")?)
                    .map_err(|_| (INVALID_PARAMS, "id is not a command".to_owned()))?,
            },
            "showMessage" => HostCall::ShowMessage {
                title: text("title").unwrap_or_default(),
                text: text("text")?,
            },
            other => return Err((METHOD_NOT_FOUND, format!("no host method {other:?}"))),
        })
    }
}

/// `name` cut to `ITEM_NAME_MAX` bytes at a character boundary, with control characters (a tab
/// would split a menu label from its key) replaced by spaces.
fn label(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut end = clean.len().min(ITEM_NAME_MAX);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    clean[..end].to_owned()
}

fn parse_shortcut(value: &Value) -> Option<Shortcut> {
    let key = value.get("key")?.as_str()?.to_ascii_uppercase();
    let valid = (key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()))
        || key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n));
    if !valid {
        log::debug!("plugin_rpc: ignoring an invalid shortcut key");
        return None;
    }
    let flag = |name: &str| value.get(name).and_then(Value::as_bool).unwrap_or(false);
    // A key without Cmd (`ctrl`, CMD-MAC-1) or Alt would take typing from every document.
    if !flag("ctrl") && !flag("alt") {
        log::debug!("plugin_rpc: ignoring a shortcut without Cmd, Ctrl or Alt");
        return None;
    }
    Some(Shortcut {
        ctrl: flag("ctrl"),
        alt: flag("alt"),
        shift: flag("shift"),
        key,
    })
}

fn parse_items(value: &Value) -> Result<Vec<FuncItem>, Error> {
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Protocol("getFuncsArray did not answer an items array".into()))?;
    if items.len() > MAX_ITEMS {
        return Err(Error::Protocol(format!(
            "getFuncsArray declared {} items; the limit is {MAX_ITEMS}",
            items.len()
        )));
    }
    Ok(items
        .iter()
        .map(|item| {
            if item.get("separator").and_then(Value::as_bool) == Some(true) {
                return FuncItem::Separator;
            }
            FuncItem::Command {
                name: label(item.get("name").and_then(Value::as_str).unwrap_or_default()),
                shortcut: item.get("shortcut").and_then(parse_shortcut),
                checked: item.get("checked").and_then(Value::as_bool) == Some(true),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NPPN_CMDLINEPLUGINMSG (`Notepad_plus_msgs.h:1240`, `NPPN_FIRST + 28`) carries the whole
    /// `-pluginMessage=` text; each plugin picks out its own arguments.
    #[test]
    fn the_command_line_message_carries_its_text() {
        assert_eq!(
            Notification::CmdLinePluginMsg("A=1;B=2".into()).params(),
            json!({"name": "NPPN_CMDLINEPLUGINMSG", "code": 1028, "path": null, "message": "A=1;B=2"})
        );
    }

    #[test]
    fn host_calls_parse_and_refuse_unknown_or_bad_params() {
        assert_eq!(
            HostCall::parse("setSelection", &json!({"start": 1, "end": 4})),
            Ok(HostCall::SetSelection { start: 1, end: 4 })
        );
        assert_eq!(
            HostCall::parse("deleteFile", &json!({})).map_err(|e| e.0),
            Err(METHOD_NOT_FOUND)
        );
        assert_eq!(
            HostCall::parse("replaceSelection", &json!({"text": 3})).map_err(|e| e.0),
            Err(INVALID_PARAMS)
        );
        assert_eq!(
            HostCall::parse("menuCommand", &json!({"id": 5_000_000_000u64})).map_err(|e| e.0),
            Err(INVALID_PARAMS)
        );
    }

    /// PLUG-MENU-1: a null function is a separator; labels fit `menuItemSize`; a bad key is
    /// dropped, not the item.
    #[test]
    fn func_items_follow_the_func_item_rules() {
        let long = "é".repeat(40);
        let items = parse_items(&json!({"items": [
            {"name": "Upper\tcase", "shortcut": {"ctrl": true, "key": "u"}},
            {"separator": true},
            {"name": long, "shortcut": {"key": "Enter"}, "checked": true},
        ]}))
        .expect("items");
        assert_eq!(
            items[0],
            FuncItem::Command {
                name: "Upper case".into(),
                shortcut: Some(Shortcut {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    key: "U".into()
                }),
                checked: false
            }
        );
        assert_eq!(items[1], FuncItem::Separator);
        let FuncItem::Command {
            name,
            shortcut,
            checked,
        } = &items[2]
        else {
            panic!("command")
        };
        assert!(name.len() <= ITEM_NAME_MAX && name.len() == 62);
        assert_eq!(*shortcut, None);
        assert!(checked);
        // Red team P3: a key with no Cmd (ctrl), Ctrl or Alt would take typing; refused.
        for bare in [
            json!({"key": "a"}),
            json!({"shift": true, "key": "a"}),
            json!({"key": "F5"}),
            json!({"shift": true, "key": "F5"}),
        ] {
            assert_eq!(parse_shortcut(&bare), None, "{bare}");
        }
        assert!(parse_shortcut(&json!({"alt": true, "key": "F5"})).is_some());
        let too_many = json!({"items": vec![json!({"separator": true}); MAX_ITEMS + 1]});
        assert!(parse_items(&too_many).is_err());
    }
}
