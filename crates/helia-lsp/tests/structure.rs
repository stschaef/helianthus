//! Structure-edit code actions on a temp copy of `fixtures/structure`:
//! which actions appear where, and executing them: a `workspace/applyEdit`
//! (text edits plus file creation/deletion, computed from unsaved buffers)
//! for clients with resource operations, an on-disk edit otherwise.

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::Url;
use serde_json::{Value, json};

struct Ed {
    conn: Connection,
    next: i32,
    /// Server-to-client requests seen (method, params).
    requests: Vec<(String, Value)>,
}

fn url(p: &Utf8Path) -> Url {
    Url::from_file_path(p).unwrap()
}

impl Ed {
    fn start(root: &Utf8Path, resource_ops: bool) -> Ed {
        let (server, conn) = Connection::memory();
        std::thread::spawn(move || {
            helia_lsp::run(server, helia_lsp::Options { root: None, socket: None, in_process: true }).unwrap();
        });
        let mut e = Ed { conn, next: 0, requests: vec![] };
        let ws = if resource_ops {
            json!({ "workspaceEdit": { "documentChanges": true, "resourceOperations": ["create", "rename", "delete"] } })
        } else {
            json!({})
        };
        e.request(
            "initialize",
            json!({ "processId": null, "rootUri": url(root), "capabilities": { "workspace": ws } }),
        );
        e.notify("initialized", json!({}));
        e
    }

    fn notify(&mut self, m: &str, p: Value) {
        self.conn.sender.send(Notification::new(m.into(), p).into()).unwrap();
    }

    fn request(&mut self, m: &str, p: Value) -> Value {
        self.next += 1;
        let id = RequestId::from(self.next);
        self.conn.sender.send(Request::new(id.clone(), m.into(), p).into()).unwrap();
        loop {
            match self.conn.receiver.recv_timeout(Duration::from_secs(120)).expect("response") {
                Message::Response(r) if r.id == id => {
                    if let Some(e) = r.error {
                        panic!("{m}: {e:?}");
                    }
                    return r.result.unwrap_or(Value::Null);
                }
                Message::Request(req) => {
                    self.requests.push((req.method.clone(), req.params.clone()));
                    let result =
                        if req.method == "workspace/applyEdit" { json!({ "applied": true }) } else { Value::Null };
                    self.conn.sender.send(Response::new_ok(req.id, result).into()).unwrap();
                }
                _ => {}
            }
        }
    }

    fn open(&mut self, path: &Utf8Path) -> (Url, String) {
        let text = std::fs::read_to_string(path).unwrap();
        let u = url(path);
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": u, "languageId": "helia", "version": 1, "text": text } }),
        );
        (u, text)
    }

    fn actions_at(&mut self, u: &Url, text: &str, needle: &str) -> Vec<Value> {
        let off = text.find(needle).unwrap_or_else(|| panic!("{needle:?} not in text"));
        let line = text[..off].matches('\n').count();
        let pos = json!({ "line": line, "character": 0 });
        let r = self.request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": u }, "range": { "start": pos, "end": pos }, "context": { "diagnostics": [] } }),
        );
        r.as_array().cloned().unwrap_or_default()
    }

    fn run(&mut self, action: &Value) -> Value {
        let c = &action["command"];
        self.request("workspace/executeCommand", json!({ "command": c["command"], "arguments": c["arguments"] }))
    }
}

fn titles(a: &[Value]) -> Vec<String> {
    a.iter().map(|x| x["title"].as_str().unwrap_or_default().to_string()).collect()
}

fn find<'a>(a: &'a [Value], title: &str) -> &'a Value {
    a.iter()
        .find(|x| x["title"].as_str().is_some_and(|t| t.starts_with(title)))
        .unwrap_or_else(|| panic!("no {title:?} in {:?}", titles(a)))
}

/// Apply a text edit (UTF-16 positions) to `text`.
fn apply(text: &str, e: &Value) -> String {
    let idx = helia_lsp::text::LineIndex::new(text);
    let pos = |p: &Value| {
        idx.offset(
            text,
            lsp_types::Position::new(p["line"].as_u64().unwrap() as u32, p["character"].as_u64().unwrap() as u32),
        )
    };
    let (a, b) = (pos(&e["range"]["start"]), pos(&e["range"]["end"]));
    format!("{}{}{}", &text[..a], e["newText"].as_str().unwrap(), &text[b..])
}

fn setup() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::pin_time();
    helia_testing::temp_fixture("structure")
}

#[test]
fn extract_via_workspace_edit_from_unsaved_buffer() {
    let (_t, root) = setup();
    let mut ed = Ed::start(&root, true);
    let p = root.join("entries/str-0001.hel");
    let (u, disk) = ed.open(&p);
    // Unsaved change in the section.
    let text = disk.replace("Nothing to see.", "Nothing to see (unsaved).");
    ed.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": u, "version": 2 }, "contentChanges": [{ "text": text }] }),
    );
    let acts = ed.actions_at(&u, &text, "== Aside");
    assert!(titles(&acts).contains(&"Extract section to new entry".to_string()), "{:?}", titles(&acts));
    assert_eq!(find(&acts, "Extract")["kind"], "refactor.extract");
    // Not on a heading line: no structure actions.
    assert!(ed.actions_at(&u, &text, "Plain   text").iter().all(|a| !a["title"].as_str().unwrap().contains("section")));

    let rep = ed.run(find(&acts, "Extract section"));
    assert_eq!(rep["dry_run"], true);
    let id = rep["new_id"].as_str().unwrap().to_string();
    // Disk untouched: the client applies the edit.
    assert_eq!(std::fs::read_to_string(&p).unwrap(), disk);
    assert!(!root.join(format!("entries/{id}.hel")).exists());
    let (_, edit) = ed.requests.iter().find(|(m, _)| m == "workspace/applyEdit").expect("applyEdit sent");
    let ops = edit["edit"]["documentChanges"].as_array().unwrap();
    let text_edits: Vec<&Value> = ops.iter().filter(|o| o.get("textDocument").is_some()).collect();
    let src_edit = text_edits.iter().find(|o| o["textDocument"]["uri"] == u.as_str()).unwrap();
    assert_eq!(src_edit["textDocument"]["version"], 2, "versioned against the buffer");
    let after = apply(&text, &src_edit["edits"][0]);
    assert!(after.contains(&format!("#helia.transclude(\"{id}\", level: 2)\n")), "{after}");
    assert!(!after.contains("unsaved"));
    let create = ops.iter().find(|o| o["kind"] == "create").expect("create op");
    let new_uri = create["uri"].as_str().unwrap();
    assert!(new_uri.ends_with(&format!("{id}.hel")));
    let new_edit = text_edits.iter().find(|o| o["textDocument"]["uri"] == new_uri).unwrap();
    assert!(new_edit["edits"][0]["newText"].as_str().unwrap().contains("Nothing to see (unsaved)."));
}

#[test]
fn inline_and_refile_actions() {
    let (_t, root) = setup();
    let mut ed = Ed::start(&root, true);
    let (u5, t5) = ed.open(&root.join("entries/str-0005.hel"));
    let acts = ed.actions_at(&u5, &t5, "#helia.transclude(\"str-0006\")");
    assert_eq!(find(&acts, "Inline transclusion")["kind"], "refactor.inline");
    let del = find(&acts, "Inline transclusion and delete str-0006");
    let rep = ed.run(del);
    assert_eq!(rep["deleted"], "str-0006");
    let (_, edit) = ed.requests.iter().rev().find(|(m, _)| m == "workspace/applyEdit").unwrap();
    let ops = edit["edit"]["documentChanges"].as_array().unwrap();
    assert!(ops.iter().any(|o| o["kind"] == "delete" && o["uri"].as_str().unwrap().ends_with("str-0006.hel")));
    let e = ops.iter().find(|o| o["textDocument"]["uri"] == u5.as_str()).unwrap();
    let after = apply(&t5, &e["edits"][0]);
    assert!(after.contains("= Child *entry*\nChild body #thm[x] <kid>\n\n== Child section\n"), "{after}");
    assert!(after.starts_with("#import \"str-0003\": thm\n"));

    // Refile targets: the entry transcluding this one.
    let (u6, t6) = ed.open(&root.join("entries/str-0006.hel"));
    let acts = ed.actions_at(&u6, &t6, "= Child section");
    let r = find(&acts, "Refile section to Parent (str-0005)");
    assert_eq!(r["command"]["command"], "helia.refileSection");
    let rep = ed.run(r);
    assert_eq!(rep["op"], "refile");
}

#[test]
fn clients_without_resource_operations_get_disk_edits() {
    let (_t, root) = setup();
    let mut ed = Ed::start(&root, false);
    let p = root.join("entries/str-0001.hel");
    let (u, text) = ed.open(&p);
    let acts = ed.actions_at(&u, &text, "= Later");
    let rep = ed.run(find(&acts, "Extract section"));
    assert_eq!(rep["applied"], true);
    let id = rep["new_id"].as_str().unwrap();
    assert!(root.join(format!("entries/{id}.hel")).exists());
    assert!(std::fs::read_to_string(&p).unwrap().ends_with(&format!("#helia.transclude(\"{id}\")\n")));
    assert!(ed.requests.iter().all(|(m, _)| m != "workspace/applyEdit"));
}
