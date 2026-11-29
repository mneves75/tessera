//! AI agent mode's policy (ADR 0021): every tool call pi makes reaches [`decide`], which answers
//! it from the documents open in the window, proposes an edit for the user, or refuses. Nothing
//! here reads or writes a file, runs a process or reaches the network; a proposal changes a
//! document only when the user applies it ([`apply`]).

use std::ops::Range;

use editor::Editor;
use gpui::{App, Entity, WeakEntity};
use language::{Buffer, BufferSnapshot};
use serde_json::{Value, json};
use workspace::Workspace;

/// The most text one `tessera_read_document` call returns, in bytes.
pub(crate) const READ_LIMIT: usize = 64 * 1024;
/// The most lines one `tessera_find` call returns.
const FIND_LIMIT: usize = 200;

/// A document open in the window, as the policy sees it: its id is its position in the list.
#[cfg(test)]
pub(crate) struct OpenDocument {
    pub name: String,
    /// The editor's text, every break as `\n`.
    pub text: String,
}

/// An edit the model proposed, of the LF text of document `document` (an index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edit {
    pub document: usize,
    pub range: Range<usize>,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Answer(String),
    Propose(Edit),
    Refuse(String),
}

/// Validates mode, tool name, handles `tessera_list_open_documents`, or resolves the 1-based id.
fn decide_common<S: AsRef<str>>(
    agent_mode: bool,
    names: &[S],
    tool: &str,
    arguments: &Value,
) -> Result<usize, Outcome> {
    if !agent_mode {
        return Err(Outcome::Refuse("agent mode is off: no tool may run".into()));
    }
    if !pi_rpc::AGENT_TOOLS.contains(&tool) {
        return Err(Outcome::Refuse(format!("{tool} is not a Tessera tool")));
    }
    if tool == "tessera_list_open_documents" {
        let list: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(at, name)| json!({"id": (at + 1).to_string(), "name": name.as_ref()}))
            .collect();
        return Err(Outcome::Answer(Value::Array(list).to_string()));
    }
    find_document_index(names.len(), arguments).map_err(Outcome::Refuse)
}

fn read_slice(
    len: usize,
    is_boundary: impl Fn(usize) -> bool,
    slice: impl FnOnce(Range<usize>) -> String,
    arguments: &Value,
) -> Outcome {
    let offset = arguments["offset"].as_u64().unwrap_or(0) as usize;
    if offset > len || !is_boundary(offset) {
        return Outcome::Refuse(format!("offset {offset} is not in the document"));
    }
    let mut end = (offset + READ_LIMIT).min(len);
    while !is_boundary(end) {
        end -= 1;
    }
    let next = (end < len).then_some(end);
    Outcome::Answer(json!({"text": slice(offset..end), "next_offset": next}).to_string())
}

fn decide_text_op(at: usize, text: &str, tool: &str, arguments: &Value) -> Outcome {
    match tool {
        "tessera_find" => {
            let needle = arguments["text"].as_str().unwrap_or_default();
            if needle.is_empty() || needle.contains('\n') {
                return Outcome::Refuse("find needs one line of text".into());
            }
            let lines: Vec<String> = text
                .split('\n')
                .enumerate()
                .filter(|(_, line)| line.contains(needle))
                .take(FIND_LIMIT)
                .map(|(row, line)| format!("{}: {line}", row + 1))
                .collect();
            Outcome::Answer(if lines.is_empty() {
                "no match".into()
            } else {
                lines.join("\n")
            })
        }
        _ => {
            // tessera_propose_edit. Breaks are `\n` in the editor's text; a model's CR LF is one.
            let old_text = arguments["old_text"]
                .as_str()
                .unwrap_or_default()
                .replace("\r\n", "\n");
            let new_text = arguments["new_text"]
                .as_str()
                .unwrap_or_default()
                .replace("\r\n", "\n");
            if old_text.is_empty() {
                return Outcome::Refuse("old_text is empty".into());
            }
            let mut found = text.match_indices(&old_text);
            match (found.next(), found.next()) {
                (Some((start, _)), None) => Outcome::Propose(Edit {
                    document: at,
                    range: start..start + old_text.len(),
                    old_text,
                    new_text,
                }),
                (None, _) => Outcome::Refuse("old_text is not in the document".into()),
                (Some(_), Some(_)) => {
                    Outcome::Refuse("old_text occurs more than once; quote more of it".into())
                }
            }
        }
    }
}

/// Decides one tool call over open document handles, reading only titles for list, only the
/// 64 KiB slice of the named document for read, and copying only that one document for find/edit.
pub(crate) fn decide_buffers(
    agent_mode: bool,
    documents: &[(String, Entity<Buffer>)],
    tool: &str,
    arguments: &Value,
    cx: &App,
) -> Outcome {
    let names: Vec<&str> = documents.iter().map(|(name, _)| name.as_str()).collect();
    let at = match decide_common(agent_mode, &names, tool, arguments) {
        Ok(at) => at,
        Err(outcome) => return outcome,
    };
    let buffer = &documents[at].1;
    if tool == "tessera_read_document" {
        let snapshot = buffer.read(cx).snapshot();
        return read_slice(
            snapshot.len(),
            |index| snapshot.as_rope().is_char_boundary(index),
            |range| snapshot.text_for_range(range).collect(),
            arguments,
        );
    }
    let text = buffer.read(cx).text();
    decide_text_op(at, &text, tool, arguments)
}

/// Decides one tool call over pure in-memory documents (used by policy unit tests).
#[cfg(test)]
pub(crate) fn decide(
    agent_mode: bool,
    documents: &[OpenDocument],
    tool: &str,
    arguments: &Value,
) -> Outcome {
    let names: Vec<&str> = documents.iter().map(|d| d.name.as_str()).collect();
    let at = match decide_common(agent_mode, &names, tool, arguments) {
        Ok(at) => at,
        Err(outcome) => return outcome,
    };
    let text = &documents[at].text;
    if tool == "tessera_read_document" {
        return read_slice(
            text.len(),
            |index| text.is_char_boundary(index),
            |range| text[range].to_owned(),
            arguments,
        );
    }
    decide_text_op(at, text, tool, arguments)
}

/// The document index an argument names by id. A path, or an id of no open document, is refused.
fn find_document_index(count: usize, arguments: &Value) -> Result<usize, String> {
    let id = arguments["document"].as_str().unwrap_or_default();
    if id.contains('/') || id.contains('\\') || id.starts_with('~') {
        return Err("documents are named by id, not by path".into());
    }
    id.parse::<usize>()
        .ok()
        .and_then(|id| id.checked_sub(1))
        .filter(|&at| at < count)
        .ok_or_else(|| format!("no open document has the id {id:?}"))
}

/// The line the AI panel shows while agent mode is on.
pub(crate) fn scope_line(names: &[String]) -> String {
    if names.is_empty() {
        "can read and edit: no open documents".into()
    } else {
        format!("can read and edit: {}", names.join(", "))
    }
}

/// A proposal shown in the AI panel: the edit, and the buffer and snapshot it was made against.
pub(crate) struct Proposal {
    pub name: String,
    pub edit: Edit,
    pub buffer: WeakEntity<Buffer>,
    pub based_on: BufferSnapshot,
}

/// The window's open documents, in tab order, with their titles and buffers (no text copied).
pub(crate) fn open_document_handles(
    workspace: &Entity<Workspace>,
    cx: &App,
) -> Vec<(String, Entity<Buffer>)> {
    let mut documents: Vec<(String, Entity<Buffer>)> = Vec::new();
    for pane in workspace.read(cx).panes() {
        for item in pane.read(cx).items() {
            let Some(editor) = item.act_as::<Editor>(cx) else {
                continue;
            };
            let multi_buffer = editor.read(cx).buffer().read(cx);
            let Some(buffer) = multi_buffer.as_singleton() else {
                continue;
            };
            if documents.iter().any(|(_, seen)| *seen == buffer) {
                continue;
            }
            let name = multi_buffer.title(cx).to_string();
            documents.push((name, buffer));
        }
    }
    documents
}

/// Applies a proposal as one undoable edit through `Documents::apply_view_edits`, against the
/// snapshot it was proposed on: a document changed since, read-only or closed is refused, so no
/// text outside the proposal can change.
pub(crate) fn apply(proposal: &Proposal, cx: &mut App) -> Result<(), String> {
    let buffer = proposal
        .buffer
        .upgrade()
        .ok_or_else(|| format!("{} was closed", proposal.name))?;
    let documents = crate::documents::global(cx).ok_or("no document registry")?;
    let (format, _) = documents
        .format_of(&buffer, cx)
        .ok_or_else(|| format!("{} is not a document", proposal.name))?;
    let format = format.ok_or_else(|| format!("{} has no format", proposal.name))?;
    if proposal
        .based_on
        .text_for_range(proposal.edit.range.clone())
        .collect::<String>()
        != proposal.edit.old_text
    {
        return Err("the proposal does not match the text it was made on".into());
    }
    let applied = npp_core::doc::Applied::of_edits(
        vec![(proposal.edit.range.clone(), proposal.edit.new_text.clone())],
        &format.exceptions,
    );
    documents
        .apply_view_edits(&buffer, &proposal.based_on, &format, &applied, cx)
        .map_err(|refusal| refusal.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> Vec<OpenDocument> {
        vec![
            OpenDocument {
                name: "a.txt".into(),
                text: "alpha\nbeta\nalpha beta\n".into(),
            },
            OpenDocument {
                name: "new 1".into(),
                text: "x".repeat(READ_LIMIT + 10),
            },
        ]
    }

    fn refused(outcome: Outcome) -> bool {
        matches!(outcome, Outcome::Refuse(_))
    }

    /// The negative control (roadmap M9 exit): with agent mode off every call is refused, even one
    /// that would be allowed with it on.
    #[test]
    fn with_agent_mode_off_every_tool_call_is_refused() {
        for tool in pi_rpc::AGENT_TOOLS {
            let outcome = decide(false, &docs(), tool, &json!({"document": "1", "text": "a"}));
            assert!(refused(outcome), "{tool}");
        }
    }

    /// The negative control: a document that is not open, or any path, is refused; so are pi's
    /// built-in tools and anything else Tessera did not define.
    #[test]
    fn closed_documents_paths_and_other_tools_are_refused() {
        for document in ["3", "0", "-1", "a.txt", "/etc/passwd", "~/x", "..\\x", ""] {
            let outcome = decide(
                true,
                &docs(),
                "tessera_read_document",
                &json!({"document": document}),
            );
            assert!(refused(outcome), "{document:?}");
        }
        for tool in [
            "read", "bash", "edit", "write", "grep", "find", "ls", "mcp__x",
        ] {
            assert!(
                refused(decide(true, &docs(), tool, &json!({"path": "/etc/passwd"}))),
                "{tool}"
            );
        }
    }

    #[test]
    fn listing_reading_and_finding_answer_from_open_documents() {
        let Outcome::Answer(list) =
            decide(true, &docs(), "tessera_list_open_documents", &json!({}))
        else {
            panic!("an answer")
        };
        assert_eq!(
            list,
            r#"[{"id":"1","name":"a.txt"},{"id":"2","name":"new 1"}]"#
        );
        let Outcome::Answer(read) = decide(
            true,
            &docs(),
            "tessera_read_document",
            &json!({"document": "2"}),
        ) else {
            panic!("an answer")
        };
        let read: Value = serde_json::from_str(&read).expect("json");
        assert_eq!(
            read["text"].as_str().expect("text").len(),
            READ_LIMIT,
            "bounded"
        );
        assert_eq!(read["next_offset"], READ_LIMIT);
        assert_eq!(
            decide(
                true,
                &docs(),
                "tessera_find",
                &json!({"document": "1", "text": "beta"})
            ),
            Outcome::Answer("2: beta\n3: alpha beta".into())
        );
        assert!(refused(decide(
            true,
            &docs(),
            "tessera_find",
            &json!({"document": "1", "text": ""})
        )));
    }

    #[test]
    fn the_scope_line_names_the_open_documents() {
        assert_eq!(
            scope_line(&["a.txt".into(), "new 1".into()]),
            "can read and edit: a.txt, new 1"
        );
        assert_eq!(scope_line(&[]), "can read and edit: no open documents");
    }

    #[test]
    fn a_proposal_needs_text_found_exactly_once() {
        assert_eq!(
            decide(
                true,
                &docs(),
                "tessera_propose_edit",
                &json!({"document": "1", "old_text": "beta\r\nalpha", "new_text": "B"})
            ),
            Outcome::Propose(Edit {
                document: 0,
                range: 6..16,
                old_text: "beta\nalpha".into(),
                new_text: "B".into(),
            })
        );
        for old in ["alpha", "", "gamma"] {
            let call = json!({"document": "1", "old_text": old, "new_text": "x"});
            assert!(
                refused(decide(true, &docs(), "tessera_propose_edit", &call)),
                "{old:?}"
            );
        }
    }

    /// Apply changes only the proposed text, as one undo step; once the document changed after
    /// the proposal, Apply is refused and the document keeps the user's text.
    #[gpui::test]
    async fn a_proposal_applies_as_one_undo_and_is_refused_once_the_text_changed(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("a.txt", b"one\r\ntwo\r\nthree\r\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let propose = |cx: &mut gpui::TestAppContext, old: &str, new: &str| {
            cx.update(|cx| {
                let open = open_document_handles(&workspace, cx);
                let call = json!({"document": "1", "old_text": old, "new_text": new});
                let Outcome::Propose(edit) =
                    decide_buffers(true, &open, "tessera_propose_edit", &call, cx)
                else {
                    panic!("a proposal")
                };
                let (name, buffer) = &open[edit.document];
                Proposal {
                    name: name.clone(),
                    based_on: buffer.read(cx).snapshot(),
                    buffer: buffer.downgrade(),
                    edit,
                }
            })
        };
        let proposal = propose(cx, "two", "2\n2");
        cx.update(|cx| apply(&proposal, cx)).expect("applied");
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "one\n2\n2\nthree\n");
        buffer.update(cx, |b, cx| b.undo(cx));
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "one\ntwo\nthree\n",
            "one undo"
        );

        let stale = propose(cx, "three", "3");
        buffer.update(cx, |b, cx| b.edit([(0..3, "ONE")], None, cx));
        assert!(
            cx.update(|cx| apply(&stale, cx)).is_err(),
            "a changed document refuses"
        );
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "ONE\ntwo\nthree\n");

        let mut forged = propose(cx, "two", "2");
        forged.edit.range = 0..3;
        assert!(
            cx.update(|cx| apply(&forged, cx)).is_err(),
            "an edit outside its text refuses"
        );
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "ONE\ntwo\nthree\n");
    }

    #[gpui::test]
    async fn decide_buffers_lists_titles_and_reads_bounded_slice(cx: &mut gpui::TestAppContext) {
        let big = "x".repeat(READ_LIMIT + 10);
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("big.txt", big.as_bytes(), cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        cx.update(|cx| {
            let handles = open_document_handles(&workspace, cx);
            assert_eq!(handles.len(), 1);
            let Outcome::Answer(list) =
                decide_buffers(true, &handles, "tessera_list_open_documents", &json!({}), cx)
            else {
                panic!("list answer")
            };
            assert!(list.contains("big.txt"), "{list}");
            let Outcome::Answer(read) = decide_buffers(
                true,
                &handles,
                "tessera_read_document",
                &json!({"document": "1"}),
                cx,
            ) else {
                panic!("read answer")
            };
            let read: Value = serde_json::from_str(&read).expect("json");
            assert_eq!(read["text"].as_str().expect("text").len(), READ_LIMIT);
            assert_eq!(read["next_offset"], READ_LIMIT);
        });
    }
}
