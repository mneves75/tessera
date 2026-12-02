//! AI agent mode's policy (ADR 0021): every tool call pi makes reaches [`decide`], which answers
//! it from the documents open in the window, proposes an edit for the user, or refuses. Nothing
//! here reads or writes a file, runs a process or reaches the network; a proposal changes a
//! document only when the user applies it ([`apply`]).

use std::ops::Range;
use std::path::Path;

use editor::Editor;
use gpui::{App, Entity, WeakEntity};
use language::{Buffer, BufferSnapshot};
use run_workspace::{ChangeKind, Changeset, Document, DocumentSource, RelPath, RunWorkspace};
use serde_json::{Value, json};
use workspace::Workspace;

/// The most text one `tessera_read_document` call returns, in bytes.
pub(crate) const READ_LIMIT: usize = 64 * 1024;
/// The most lines one `tessera_find` call returns.
const FIND_LIMIT: usize = 200;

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

/// Decides one tool call. `agent_mode` is the mode of the request pi is answering. A call reads
/// only what it needs: a list the titles, a read the 64 KiB slice of the one document it names,
/// and find and propose that one document's text.
pub(crate) fn decide(
    agent_mode: bool,
    documents: &[(String, Entity<Buffer>)],
    tool: &str,
    arguments: &Value,
    cx: &App,
) -> Outcome {
    if !agent_mode {
        return Outcome::Refuse("agent mode is off: no tool may run".into());
    }
    if !pi_rpc::AGENT_TOOLS.contains(&tool) {
        return Outcome::Refuse(format!("{tool} is not a Tessera tool"));
    }
    if tool == "tessera_list_open_documents" {
        let list: Vec<Value> = documents
            .iter()
            .enumerate()
            .map(|(at, (name, _))| json!({"id": (at + 1).to_string(), "name": name}))
            .collect();
        return Outcome::Answer(Value::Array(list).to_string());
    }
    let at = match find_document(documents.len(), arguments) {
        Ok(at) => at,
        Err(refusal) => return Outcome::Refuse(refusal),
    };
    // The editor's text, every break as `\n`.
    let snapshot = documents[at].1.read(cx).snapshot();
    if tool == "tessera_read_document" {
        let (len, rope) = (snapshot.len(), snapshot.as_rope());
        let offset = arguments["offset"].as_u64().unwrap_or(0) as usize;
        if offset > len || !rope.is_char_boundary(offset) {
            return Outcome::Refuse(format!("offset {offset} is not in the document"));
        }
        let mut end = (offset + READ_LIMIT).min(len);
        while !rope.is_char_boundary(end) {
            end -= 1;
        }
        let next = (end < len).then_some(end);
        let text: String = snapshot.text_for_range(offset..end).collect();
        return Outcome::Answer(json!({"text": text, "next_offset": next}).to_string());
    }
    let text = snapshot.text();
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

/// The index of the document an argument names by id, of `count` open. A path, or an id of no
/// open document, is refused.
fn find_document(count: usize, arguments: &Value) -> Result<usize, String> {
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

/// The window's open documents, in tab order, with their titles and buffers; no text is copied.
pub(crate) fn open_documents(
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

/// Converts a whole-file snapshot replacement (`original` -> `updated`, LF-normalized) into one
/// minimal single-range [`Edit`] bounded by the longest common UTF-8 prefix and suffix (KTD5,
/// ADR 0022). Two or more hunks collapse into one contiguous span so [`apply`] keeps its single
/// undoable edit and stale-snapshot refusal (AE6).
pub(crate) fn single_range_edit(document: usize, original: &str, updated: &str) -> Option<Edit> {
    let updated = updated.replace("\r\n", "\n");
    if original == updated {
        return None;
    }
    let prefix = original
        .char_indices()
        .zip(updated.char_indices())
        .take_while(|((_, a), (_, b))| a == b)
        .last()
        .map_or(0, |((idx, ch), _)| idx + ch.len_utf8());
    let orig_tail = &original[prefix..];
    let upd_tail = &updated[prefix..];
    let suffix: usize = orig_tail
        .chars()
        .rev()
        .zip(upd_tail.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let old_end = original.len() - suffix;
    let new_end = updated.len() - suffix;
    Some(Edit {
        document,
        range: prefix..old_end,
        old_text: original[prefix..old_end].to_owned(),
        new_text: updated[prefix..new_end].to_owned(),
    })
}

/// One open document captured into a Tessera ACP run snapshot (KTD5, ADR 0022).
pub(crate) struct SnapshotDoc {
    pub rel_path: RelPath,
    pub name: String,
    pub original: String,
    pub buffer: WeakEntity<Buffer>,
    pub based_on: BufferSnapshot,
}

/// Snapshots `open` documents into `<data>/runs/<run_id>/snapshot/` through `run_workspace`,
/// placing untitled documents under `untitled/` and never exposing real paths to the agent.
pub(crate) fn snapshot_open_documents(
    data_dir: &Path,
    run_id: &str,
    open: &[(String, Entity<Buffer>)],
    cx: &App,
) -> Result<(RunWorkspace, Vec<SnapshotDoc>), run_workspace::Error> {
    struct CapturedDoc {
        path: Option<std::path::PathBuf>,
        name: String,
        original: String,
        buffer: WeakEntity<Buffer>,
        based_on: BufferSnapshot,
    }
    let mut rw_docs = Vec::with_capacity(open.len());
    let mut meta: Vec<CapturedDoc> = Vec::with_capacity(open.len());
    for (name, buffer) in open {
        let buf = buffer.read(cx);
        let path = buf
            .file()
            .and_then(|f| f.as_local())
            .map(|f| f.abs_path(cx));
        let based_on = buf.snapshot();
        let text = based_on.text();
        rw_docs.push(Document {
            path: path.clone(),
            title: name.clone(),
            text: text.clone(),
        });
        meta.push(CapturedDoc {
            path,
            name: name.clone(),
            original: text,
            buffer: buffer.downgrade(),
            based_on,
        });
    }
    let workspace = RunWorkspace::from_documents(data_dir, run_id, &rw_docs)?;
    let mut snapshot_docs = Vec::with_capacity(meta.len());
    for (rel, source) in workspace.documents() {
        let found = meta.iter().position(|entry| match source {
            DocumentSource::File(p) => entry.path.as_ref() == Some(p),
            DocumentSource::Untitled(title) => entry.path.is_none() && title == &entry.name,
        });
        if let Some(ix) = found {
            let entry = &meta[ix];
            snapshot_docs.push(SnapshotDoc {
                rel_path: rel.clone(),
                name: entry.name.clone(),
                original: entry.original.clone(),
                buffer: entry.buffer.clone(),
                based_on: entry.based_on.clone(),
            });
        }
    }
    Ok((workspace, snapshot_docs))
}

/// Turns changed files in an ACP run's `changeset` into Tessera [`Proposal`]s, each carrying one
/// minimal prefix/suffix range edit bound to the document's pre-run snapshot (KTD5, AE6). Each
/// proposal holds the bytes the changeset read through descriptors bound to the snapshot, under
/// its aggregate limit; the snapshot is never opened again, so an agent still writing cannot swap
/// them after the check. At most `room` edits are offered.
pub(crate) fn proposals_from_changeset(
    changeset: &Changeset,
    snapshot_docs: &[SnapshotDoc],
    room: usize,
) -> Offer {
    let mut offer = Offer {
        proposals: Vec::new(),
        unoffered: Vec::new(),
        over: 0,
    };
    for change in &changeset.changes {
        let Some((doc_ix, doc)) = snapshot_docs
            .iter()
            .enumerate()
            .find(|(_, d)| d.rel_path == change.path)
        else {
            let why = match change.kind {
                ChangeKind::Added => "a new file",
                _ => "not an open document",
            };
            offer.unoffered.push(format!("{} ({why})", change.path));
            continue;
        };
        let updated = match change.new.as_deref().map(std::str::from_utf8) {
            Some(Ok(updated)) => updated,
            Some(Err(_)) => {
                offer
                    .unoffered
                    .push(format!("{} (not UTF-8 text)", doc.name));
                continue;
            }
            None => {
                offer.unoffered.push(format!("{} (deleted)", doc.name));
                continue;
            }
        };
        let Some(edit) = single_range_edit(doc_ix, &doc.original, updated) else {
            continue;
        };
        if offer.proposals.len() == room {
            offer.over += 1;
            continue;
        }
        offer.proposals.push(Proposal {
            name: doc.name.clone(),
            edit,
            buffer: doc.buffer.clone(),
            based_on: doc.based_on.clone(),
        });
    }
    offer
}

/// What one changeset offers for review (R8): what it does not offer is named, except a change of
/// line endings alone.
pub(crate) struct Offer {
    pub proposals: Vec<Proposal>,
    /// Each change that is no edit to an open document, named with the reason.
    pub unoffered: Vec<String>,
    /// The edits past `room`.
    pub over: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;

    /// Two open documents, as `open_documents` gives them: a short one and one past the read cap.
    fn docs(cx: &mut App) -> Vec<(String, Entity<Buffer>)> {
        [
            ("a.txt", "alpha\nbeta\nalpha beta\n".to_owned()),
            ("new 1", "x".repeat(READ_LIMIT + 10)),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), cx.new(|cx| Buffer::local(text, cx))))
        .collect()
    }

    fn refused(outcome: Outcome) -> bool {
        matches!(outcome, Outcome::Refuse(_))
    }

    /// The negative control (roadmap M9 exit): with agent mode off every call is refused, even one
    /// that would be allowed with it on.
    #[gpui::test]
    fn with_agent_mode_off_every_tool_call_is_refused(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let docs = docs(cx);
            let decide_in =
                |mode, tool: &str, arguments: &Value| decide(mode, &docs, tool, arguments, cx);
            for tool in pi_rpc::AGENT_TOOLS {
                let outcome = decide_in(false, tool, &json!({"document": "1", "text": "a"}));
                assert!(refused(outcome), "{tool}");
            }
        });
    }

    /// The negative control: a document that is not open, or any path, is refused; so are pi's
    /// built-in tools and anything else Tessera did not define.
    #[gpui::test]
    fn closed_documents_paths_and_other_tools_are_refused(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let docs = docs(cx);
            let decide_in =
                |mode, tool: &str, arguments: &Value| decide(mode, &docs, tool, arguments, cx);
            for document in ["3", "0", "-1", "a.txt", "/etc/passwd", "~/x", "..\\x", ""] {
                let outcome = decide_in(
                    true,
                    "tessera_read_document",
                    &json!({"document": document}),
                );
                assert!(refused(outcome), "{document:?}");
            }
            for tool in [
                "read", "bash", "edit", "write", "grep", "find", "ls", "mcp__x",
            ] {
                assert!(
                    refused(decide_in(true, tool, &json!({"path": "/etc/passwd"}))),
                    "{tool}"
                );
            }
        });
    }

    #[gpui::test]
    fn listing_reading_and_finding_answer_from_open_documents(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let docs = docs(cx);
            let decide_in =
                |mode, tool: &str, arguments: &Value| decide(mode, &docs, tool, arguments, cx);
            let Outcome::Answer(list) = decide_in(true, "tessera_list_open_documents", &json!({}))
            else {
                panic!("an answer")
            };
            assert_eq!(
                list,
                r#"[{"id":"1","name":"a.txt"},{"id":"2","name":"new 1"}]"#
            );
            let Outcome::Answer(read) =
                decide_in(true, "tessera_read_document", &json!({"document": "2"}))
            else {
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
                decide_in(
                    true,
                    "tessera_find",
                    &json!({"document": "1", "text": "beta"})
                ),
                Outcome::Answer("2: beta\n3: alpha beta".into())
            );
            assert!(refused(decide_in(
                true,
                "tessera_find",
                &json!({"document": "1", "text": ""})
            )));
        });
    }

    #[test]
    fn the_scope_line_names_the_open_documents() {
        assert_eq!(
            scope_line(&["a.txt".into(), "new 1".into()]),
            "can read and edit: a.txt, new 1"
        );
        assert_eq!(scope_line(&[]), "can read and edit: no open documents");
    }

    #[gpui::test]
    fn a_proposal_needs_text_found_exactly_once(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let docs = docs(cx);
            let decide_in =
                |mode, tool: &str, arguments: &Value| decide(mode, &docs, tool, arguments, cx);
            assert_eq!(
                decide_in(
                    true,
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
                    refused(decide_in(true, "tessera_propose_edit", &call)),
                    "{old:?}"
                );
            }
        });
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
                let open = open_documents(&workspace, cx);
                let call = json!({"document": "1", "old_text": old, "new_text": new});
                let Outcome::Propose(edit) = decide(true, &open, "tessera_propose_edit", &call, cx)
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

    #[test]
    fn single_range_edit_collapses_two_hunks_on_utf8_boundaries() {
        assert_eq!(single_range_edit(0, "ação\n", "ação\n"), None);
        let edit = single_range_edit(
            0,
            "linha 1: café\nmeio igual\nlinha 3: pão\n",
            "linha 1: chá\nmeio igual\nlinha 3: bolo\n",
        )
        .expect("changed");
        assert_eq!(edit.old_text, "afé\nmeio igual\nlinha 3: pã");
        assert_eq!(edit.new_text, "há\nmeio igual\nlinha 3: bol");
        let mut rebuilt = "linha 1: café\nmeio igual\nlinha 3: pão\n".to_owned();
        rebuilt.replace_range(edit.range, &edit.new_text);
        assert_eq!(rebuilt, "linha 1: chá\nmeio igual\nlinha 3: bolo\n");
    }

    /// U9 / AE6: snapshotting open documents (saved + untitled) turns a two-hunk ACP edit in the
    /// snapshot into one single-range proposal that applies and undoes cleanly, and is refused
    /// once the buffer changes after the snapshot.
    #[gpui::test]
    async fn acp_snapshot_proposes_two_hunks_and_refuses_stale_ae6(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("doc.txt", b"first\nmiddle\nlast\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let data = tempfile::tempdir().expect("data");

        let (run_ws, docs) = cx.update(|cx| {
            let open = open_documents(&workspace, cx);
            snapshot_open_documents(data.path(), "u9-test", &open, cx).expect("snapshot")
        });
        assert_eq!(docs.len(), 1);
        let snap_file = run_ws.snapshot_dir().join(docs[0].rel_path.as_str());
        assert!(snap_file.is_file(), "snapshot wrote open document");

        // Simulate an ACP agent editing two separate hunks in the snapshot.
        std::fs::write(&snap_file, "FIRST\nmiddle\nLAST\n").expect("agent edit");
        let changeset = run_ws.changeset().expect("changeset");
        let proposals = proposals_from_changeset(&changeset, &docs, 1).proposals;
        assert_eq!(proposals.len(), 1, "two hunks collapse into one proposal");
        assert_eq!(proposals[0].edit.old_text, "first\nmiddle\nlast");
        assert_eq!(proposals[0].edit.new_text, "FIRST\nmiddle\nLAST");

        cx.update(|cx| apply(&proposals[0], cx)).expect("apply");
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "FIRST\nmiddle\nLAST\n"
        );
        buffer.update(cx, |b, cx| b.undo(cx));
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "first\nmiddle\nlast\n",
            "single undo step"
        );

        // AE6: mutating the document after the snapshot makes the same proposal refuse.
        buffer.update(cx, |b, cx| b.edit([(0..5, "user!")], None, cx));
        assert!(
            cx.update(|cx| apply(&proposals[0], cx)).is_err(),
            "AE6: stale ACP proposal refused"
        );
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "user!\nmiddle\nlast\n"
        );
    }

    /// A proposal carries the bytes the changeset read (bound, under its aggregate limit), never
    /// what the snapshot file holds later: an agent still writing cannot swap them afterwards.
    #[gpui::test]
    async fn acp_proposals_use_the_changesets_bytes_not_a_later_read(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("doc.txt", b"first\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let data = tempfile::tempdir().expect("data");
        let (run_ws, docs) = cx.update(|cx| {
            let open = open_documents(&workspace, cx);
            snapshot_open_documents(data.path(), "u9-reread", &open, cx).expect("snapshot")
        });
        let snap_file = run_ws.snapshot_dir().join(docs[0].rel_path.as_str());
        std::fs::write(&snap_file, "checked\n").expect("agent edit");
        let changeset = run_ws.changeset().expect("changeset");
        std::fs::write(&snap_file, "swapped after the check\n").expect("late write");

        let proposals = proposals_from_changeset(&changeset, &docs, 1).proposals;
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].edit.new_text, "checked");
    }

    /// R8: a change that is no edit to an open document (a new file, a deletion, bytes that are
    /// not text) and an edit past the room left are each named, never dropped without a word.
    #[gpui::test]
    async fn acp_changes_that_are_not_offered_are_named(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("doc.txt", b"first\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let data = tempfile::tempdir().expect("data");
        let (run_ws, docs) = cx.update(|cx| {
            let open = open_documents(&workspace, cx);
            snapshot_open_documents(data.path(), "u9-unoffered", &open, cx).expect("snapshot")
        });
        let name = &docs[0].name;
        let snapshot = run_ws.snapshot_dir();
        let snap_file = snapshot.join(docs[0].rel_path.as_str());

        std::fs::write(snapshot.join("new.md"), "# nova\n").expect("added");
        std::fs::write(&snap_file, [0xff, 0xfe, b'\n']).expect("not text");
        let offer = proposals_from_changeset(&run_ws.changeset().expect("changeset"), &docs, 1);
        assert!(offer.proposals.is_empty());
        let mut unoffered = offer.unoffered;
        unoffered.sort();
        let mut expected = [
            format!("{name} (not UTF-8 text)"),
            "new.md (a new file)".to_owned(),
        ];
        expected.sort();
        assert_eq!(unoffered, expected);
        assert_eq!(offer.over, 0);
        std::fs::remove_file(snapshot.join("new.md")).expect("unadd");

        std::fs::write(&snap_file, "second\n").expect("edit");
        let offer = proposals_from_changeset(&run_ws.changeset().expect("changeset"), &docs, 0);
        assert!(offer.proposals.is_empty(), "no room left");
        assert!(offer.unoffered.is_empty());
        assert_eq!(offer.over, 1);

        std::fs::remove_file(&snap_file).expect("deleted");
        let offer = proposals_from_changeset(&run_ws.changeset().expect("changeset"), &docs, 1);
        assert!(offer.proposals.is_empty());
        assert_eq!(offer.unoffered, [format!("{name} (deleted)")]);
    }
}
