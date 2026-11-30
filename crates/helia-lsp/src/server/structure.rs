//! Structure-edit code actions (helia-build `structure`): on a top-level
//! heading, **Extract section to new entry** (`helia.extractSection`) and
//! **Refile section to <entry>** (`helia.refileSection`, one action per
//! candidate: entries transcluding this one and entries it links to); on a
//! transclusion alone on its line, **Inline transclusion** and **Inline
//! transclusion and delete <child>** (`helia.inlineTransclusion`).
//!
//! Executing a command asks the backend for a dry-run plan (computed from
//! the editor's buffers, which the backend holds as overlays) and sends it
//! to the client as one `workspace/applyEdit` (text edits plus create /
//! delete file operations), so unsaved buffers are edited in place. Clients
//! without resource-operation support get the edit applied on disk by the
//! backend instead.

use helia_build::structure::syntax;
use lsp_types as lt;
use serde_json::{Value, json};

use super::{Res, Server, fail, invalid, path_url};
use crate::text::LineIndex;

pub(crate) const CMD_EXTRACT: &str = "helia.extractSection";
pub(crate) const CMD_INLINE: &str = "helia.inlineTransclusion";
pub(crate) const CMD_REFILE: &str = "helia.refileSection";
pub(crate) const COMMANDS: &[&str] = &[CMD_EXTRACT, CMD_INLINE, CMD_REFILE];

/// Most refile targets offered.
const MAX_TARGETS: usize = 8;

fn action(title: String, kind: lt::CodeActionKind, command: &str, args: Vec<Value>) -> lt::CodeActionOrCommand {
    lt::CodeActionOrCommand::CodeAction(lt::CodeAction {
        title: title.clone(),
        kind: Some(kind),
        command: Some(lt::Command { title, command: command.into(), arguments: Some(args) }),
        ..Default::default()
    })
}

fn term_id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("id").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

fn term_title(v: &Value) -> Option<String> {
    v.as_object().and_then(|o| o.get("title")).and_then(Value::as_str).map(str::to_string)
}

/// One text edit turning `before` into `after` (common prefix and suffix
/// left alone), in `before`'s coordinates.
pub(crate) fn minimal_edit(before: &str, after: &str) -> lt::TextEdit {
    let mut p = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    while !before.is_char_boundary(p) || !after.is_char_boundary(p) {
        p -= 1;
    }
    let max_s = before.len().min(after.len()) - p;
    let mut s = before.bytes().rev().zip(after.bytes().rev()).take(max_s).take_while(|(a, b)| a == b).count();
    while !before.is_char_boundary(before.len() - s) || !after.is_char_boundary(after.len() - s) {
        s -= 1;
    }
    let idx = LineIndex::new(before);
    lt::TextEdit { range: idx.range(before, p..before.len() - s), new_text: after[p..after.len() - s].to_string() }
}

/// The client edit for a structure report (`files` with `before`/`after`).
pub(crate) fn workspace_edit(
    rep: &Value,
    versions: &dyn Fn(&lt::Url, &str) -> Option<i32>,
) -> Result<lt::WorkspaceEdit, String> {
    use lt::{DocumentChangeOperation as Op, ResourceOp};
    let mut ops = Vec::new();
    let files = rep["files"].as_array().ok_or("report without files")?;
    let url = |p: &str| path_url(camino::Utf8Path::new(p)).ok_or_else(|| format!("bad path {p}"));
    let text_edit = |uri: lt::Url, version: Option<i32>, edits: Vec<lt::TextEdit>| {
        Op::Edit(lt::TextDocumentEdit {
            text_document: lt::OptionalVersionedTextDocumentIdentifier { uri, version },
            edits: edits.into_iter().map(lt::OneOf::Left).collect(),
        })
    };
    for f in files {
        let path = f["path"].as_str().unwrap_or_default();
        let before = f["before"].as_str().unwrap_or_default();
        let after = f["after"].as_str().unwrap_or_default();
        let uri = url(path)?;
        match f["action"].as_str() {
            Some("modify") => {
                let v = versions(&uri, before);
                ops.push(text_edit(uri, v, vec![minimal_edit(before, after)]));
            }
            Some("create") => {
                ops.push(Op::Op(ResourceOp::Create(lt::CreateFile {
                    uri: uri.clone(),
                    options: Some(lt::CreateFileOptions { overwrite: Some(false), ignore_if_exists: Some(false) }),
                    annotation_id: None,
                })));
                let edit = lt::TextEdit { range: lt::Range::default(), new_text: after.to_string() };
                ops.push(text_edit(uri, None, vec![edit]));
            }
            Some("delete") => ops.push(Op::Op(ResourceOp::Delete(lt::DeleteFile {
                uri,
                options: Some(lt::DeleteFileOptions {
                    recursive: None,
                    ignore_if_not_exists: Some(true),
                    annotation_id: None,
                }),
            }))),
            Some("move") => {
                let to = url(f["to"].as_str().unwrap_or_default())?;
                ops.push(Op::Op(ResourceOp::Rename(lt::RenameFile {
                    old_uri: uri,
                    new_uri: to.clone(),
                    options: None,
                    annotation_id: None,
                })));
                if before != after {
                    ops.push(text_edit(to, None, vec![minimal_edit(before, after)]));
                }
            }
            other => return Err(format!("unknown file action {other:?}")),
        }
    }
    Ok(lt::WorkspaceEdit { document_changes: Some(lt::DocumentChanges::Operations(ops)), ..Default::default() })
}

impl Server<'_> {
    /// Refile targets: entries transcluding `id`, then entries it links to.
    fn refile_targets(&mut self, id: &str) -> Vec<(String, String)> {
        let Some(b) = self.backend.as_mut() else { return vec![] };
        let lit = helia_build::edit::str_lit(id);
        let mut out: Vec<(String, String)> = Vec::new();
        for q in [format!("?P -: transclude ?P {lit}"), format!("?P -: link {lit} ?P")] {
            let Ok(Value::Array(rows)) = b.query_json(&q) else { continue };
            for r in rows {
                let Some(t) = r.get("P") else { continue };
                let Some(pid) = term_id(t) else { continue };
                if pid == id || pid.starts_with('@') || out.iter().any(|(x, _)| *x == pid) {
                    continue;
                }
                let title = term_title(t).unwrap_or_else(|| pid.clone());
                out.push((pid, title));
            }
        }
        out.truncate(MAX_TARGETS);
        out
    }

    /// Structure actions at byte offset `off` of the document `url`.
    pub(super) fn structure_actions(&mut self, url: &lt::Url, off: usize, actions: &mut Vec<lt::CodeActionOrCommand>) {
        let Some(doc) = self.docs.get(url) else { return };
        let Some(id) = doc.id.clone() else { return };
        let text = doc.text.clone();
        let on_line = |start: usize, end: usize| start <= off && (off < end || (off == end && end == text.len()));
        if let Some(sec) =
            syntax::sections(&text).into_iter().find(|s| on_line(s.heading.line_start, s.heading.line_end))
        {
            let sel = json!({ "offset": sec.heading.node.start });
            actions.push(action(
                "Extract section to new entry".into(),
                lt::CodeActionKind::REFACTOR_EXTRACT,
                CMD_EXTRACT,
                vec![json!(id), sel.clone()],
            ));
            for (tid, title) in self.refile_targets(&id) {
                actions.push(action(
                    format!("Refile section to {title} ({tid})"),
                    lt::CodeActionKind::REFACTOR,
                    CMD_REFILE,
                    vec![json!(id), sel.clone(), json!(tid)],
                ));
            }
        }
        if let Some(t) =
            syntax::transclusions(&text).into_iter().find(|t| t.standalone && on_line(t.line_start, t.line_end))
        {
            let sel = json!({ "offset": t.call.start });
            actions.push(action(
                "Inline transclusion".into(),
                lt::CodeActionKind::REFACTOR_INLINE,
                CMD_INLINE,
                vec![json!(id), sel.clone(), json!(false)],
            ));
            actions.push(action(
                format!("Inline transclusion and delete {}", t.id),
                lt::CodeActionKind::REFACTOR_INLINE,
                CMD_INLINE,
                vec![json!(id), sel, json!(true)],
            ));
        }
    }

    /// Run a structure command: a dry-run plan sent as
    /// `workspace/applyEdit`, or (clients without resource operations) the
    /// edit applied on disk.
    pub(super) fn structure_command(&mut self, q: lt::ExecuteCommandParams) -> Res {
        let a = &q.arguments;
        let id = a.first().and_then(Value::as_str).ok_or_else(|| invalid("missing entry ID"))?.to_string();
        let sel = a.get(1).cloned().ok_or_else(|| invalid("missing selector"))?;
        let via_edit = self.workspace_edit_ops;
        let (method, mut params, label) = match q.command.as_str() {
            CMD_EXTRACT => ("entry.extract", json!({ "id": id, "heading": sel }), "Extract section"),
            CMD_INLINE => (
                "entry.inline",
                json!({ "id": id, "transclusion": sel, "delete_child": a.get(2).and_then(Value::as_bool).unwrap_or(false) }),
                "Inline transclusion",
            ),
            CMD_REFILE => {
                let to = a.get(2).and_then(Value::as_str).ok_or_else(|| invalid("missing destination entry"))?;
                ("entry.refile", json!({ "id": id, "heading": sel, "to": to }), "Refile section")
            }
            c => return Err(invalid(format!("unknown command {c}"))),
        };
        params["dry_run"] = json!(via_edit);
        let b = self.backend.as_mut().ok_or_else(|| fail("no project is open"))?;
        let rep = b.structure(method, params).map_err(fail)?;
        if via_edit {
            let docs = &self.docs;
            let versions = |u: &lt::Url, before: &str| docs.get(u).filter(|d| d.text == before).map(|d| d.version);
            let edit = workspace_edit(&rep, &versions).map_err(fail)?;
            self.request("workspace/applyEdit", lt::ApplyWorkspaceEditParams { label: Some(label.into()), edit });
        }
        self.dirty = true;
        if self.show_document
            && let Some(p) = rep["files"].as_array().and_then(|f| f.iter().find(|x| x["action"] == "create"))
            && let Some(uri) = p["path"].as_str().and_then(|s| path_url(camino::Utf8Path::new(s)))
        {
            self.request(
                "window/showDocument",
                lt::ShowDocumentParams { uri, external: None, take_focus: Some(false), selection: None },
            );
        }
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(before: &str, e: &lt::TextEdit) -> String {
        let mut s = before.to_string();
        crate::text::apply_change(&mut s, Some(e.range), &e.new_text);
        s
    }

    #[test]
    fn minimal_edits_apply() {
        for (a, b) in [
            ("abc\ndef\n", "abc\nXdef\n"),
            ("= A\nx\n", "#helia.transclude(\"n\")\n"),
            ("héllo wörld", "héllo wörld!"),
            ("same", "same"),
            ("", "new"),
            ("aaa", "aa"),
            ("x→y", "x←y"),
        ] {
            let e = minimal_edit(a, b);
            assert_eq!(apply(a, &e), b, "{a:?} -> {b:?}: {e:?}");
        }
    }
}
