//! T15: every LSP feature of docs/manual/cli.md against a temp copy of
//! `fixtures/minimal`. Expected IDs and titles are read from the fixture
//! files, not hard-coded.

use crate::common;

use camino::Utf8PathBuf;
use common::*;
use serde_json::{Value, json};

struct Fixture {
    _tmp: tempfile::TempDir,
    root: Utf8PathBuf,
    client: Client,
}

impl Fixture {
    /// A temp copy of fixtures/minimal with extra entry files, and a server.
    fn new(extra: &[(&str, &str)]) -> Fixture {
        helia_testing::pin_time();
        let (tmp, root) = helia_testing::temp_fixture("minimal");
        for (id, src) in extra {
            std::fs::write(root.join("entries").join(format!("{id}.hel")), src).unwrap();
        }
        let client = Client::start(&root);
        Fixture { _tmp: tmp, root, client }
    }
    fn entry(&self, id: &str) -> Utf8PathBuf {
        self.root.join("entries").join(format!("{id}.hel"))
    }
    fn src(&self, id: &str) -> String {
        std::fs::read_to_string(self.entry(id)).unwrap()
    }
    /// Open an entry from disk and wait for its first diagnostics.
    fn open(&mut self, id: &str) -> (lsp_types::Url, String, Vec<Value>) {
        let text = self.src(id);
        let u = self.client.open(&self.entry(id), &text);
        let d = self.client.diagnostics(&u, Some(1));
        (u, text, d)
    }
}

fn tdp(u: &lsp_types::Url, pos: Value) -> Value {
    json!({ "textDocument": { "uri": u }, "position": pos })
}

fn codes(diags: &[Value]) -> Vec<String> {
    diags.iter().map(|d| d["code"].as_str().unwrap_or("").to_string()).collect()
}

fn labels(items: &Value) -> Vec<String> {
    let arr = items.get("items").unwrap_or(items);
    arr.as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap().to_string()).collect()
}

fn item<'a>(items: &'a Value, label: &str) -> &'a Value {
    let arr = items.get("items").unwrap_or(items);
    arr.as_array().unwrap().iter().find(|i| i["label"] == label).unwrap_or_else(|| panic!("no item {label}"))
}

/// The enum values of a field declared in a base entry, from its source.
fn base_enum(entry: &str, field: &str) -> Vec<String> {
    let src = std::fs::read_to_string(helia_testing::base_dir().join("entries").join(format!("{entry}.hel"))).unwrap();
    let key = format!("{field}: (enum: (");
    let i = src.find(&key).unwrap() + key.len();
    let j = src[i..].find(')').unwrap() + i;
    src[i..j].split(',').map(|s| s.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty()).collect()
}

const TODO: &str = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Buy flour], status: \"pending\")\n\nSee @min-0002.\n";

#[test]
fn diagnostics_on_open_change_and_save() {
    let mut fixture = Fixture::new(&[]);
    let (u, text, d) = fixture.open("min-0001");
    assert!(!codes(&d).contains(&"E-DANGLING-LINK".to_string()), "{d:?}");

    // A dangling link appears with its exact range (UTF-16, after a
    // multi-byte character) ...
    let bad = format!("{text}\nÄ @no-such-entry here\n");
    fixture.client.change_full(&u, 2, &bad);
    let d = fixture.client.diagnostics(&u, Some(2));
    let dl = d.iter().find(|d| d["code"] == "E-DANGLING-LINK").unwrap_or_else(|| panic!("{d:?}"));
    let at = bad.find("@no-such-entry").unwrap();
    assert_eq!(dl["range"]["start"], pos_at(&bad, at));
    assert_eq!(dl["source"], "helia");
    assert_eq!(dl["severity"], 1);

    // ... and disappears when fixed.
    fixture.client.change_full(&u, 3, &text);
    let d = fixture.client.diagnostics(&u, Some(3));
    assert!(!codes(&d).contains(&"E-DANGLING-LINK".to_string()));

    // Incremental edits work too: insert a syntax/unknown-name error.
    let end = pos_at(&text, text.len());
    fixture.client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": u, "version": 4 },
                "contentChanges": [{ "range": { "start": end, "end": end }, "text": "\n#undefined-thing-xyz\n" }] }),
    );
    let d = fixture.client.diagnostics(&u, Some(4));
    assert!(d.iter().any(|d| d["severity"] == 1), "expected an error: {d:?}");

    // Save the broken buffer to disk: diagnostics are republished.
    let broken = format!("{text}\n#undefined-thing-xyz\n");
    std::fs::write(fixture.entry("min-0001"), &broken).unwrap();
    fixture.client.notify("textDocument/didSave", json!({ "textDocument": { "uri": u } }));
    let d = fixture.client.diagnostics(&u, Some(4));
    assert!(d.iter().any(|d| d["severity"] == 1));

    // Closing clears them.
    fixture.client.notify("textDocument/didClose", json!({ "textDocument": { "uri": u } }));
    let n = fixture
        .client
        .wait_for(std::time::Duration::from_secs(30), |n| {
            n.method == "textDocument/publishDiagnostics"
                && n.params["uri"] == u.as_str()
                && n.params["diagnostics"].as_array().is_some_and(|a| a.is_empty())
        })
        .expect("cleared diagnostics");
    assert!(n.params["version"].is_null());
    fixture.client.shutdown();
}

/// A name passed on with `#export` goes to its `let` in the entry that
/// defines it; the `#export` entry string goes to that entry.
#[test]
fn definition_through_export() {
    let mut fixture = Fixture::new(&[
        ("min-0101", "#export(\"min-0003\", \"greet\")\n#helia.meta(title: [Re])\n"),
        ("min-0102", "#export(\"min-0101\")\n#helia.meta(title: [Re all])\n"),
        ("min-0103", "#import \"min-0102\": greet\n#helia.meta(title: [U])\n\n#greet(\"x\")\n"),
    ]);
    let (u, text, _) = fixture.open("min-0103");
    let r = fixture.client.request("textDocument/definition", tdp(&u, pos_of(&text, "#greet(", 2))).unwrap();
    assert_eq!(r["uri"], url(&fixture.entry("min-0003")).as_str(), "{r}");
    let src3 = fixture.src("min-0003");
    assert_eq!(r["range"]["start"], pos_of(&src3, "greet(name)", 0));
    let (u1, t1, _) = fixture.open("min-0101");
    let r = fixture.client.request("textDocument/definition", tdp(&u1, pos_of(&t1, "\"min-0003\"", 3))).unwrap();
    assert_eq!(r["uri"], url(&fixture.entry("min-0003")).as_str(), "{r}");
    fixture.client.shutdown();
}

#[test]
fn definition_of_imports_links_labels_and_names() {
    let mut fixture = Fixture::new(&[(
        "min-0100",
        "#helia.meta(title: [Refs])\n\nSee @min-0001:intro and @here.\n\n= Here <here>\n",
    )]);
    let (u, text, _) = fixture.open("min-0002");
    let check = |fixture: &mut Fixture, u: &lsp_types::Url, pos: Value, id: &str| -> Value {
        let r = fixture.client.request("textDocument/definition", tdp(u, pos)).unwrap();
        assert_eq!(r["uri"], url(&fixture.entry(id)).as_str(), "{r}");
        r
    };
    // #import "min-0003"
    check(&mut fixture, &u, pos_of(&text, "\"min-0003\"", 3), "min-0003");
    // @min-0001 in prose
    check(&mut fixture, &u, pos_of(&text, "@min-0001", 2), "min-0001");
    // helia.transclude("min-0004", ..) and #include "min-0005"
    check(&mut fixture, &u, pos_of(&text, "\"min-0004\"", 2), "min-0004");
    check(&mut fixture, &u, pos_of(&text, "#include \"min-0005\"", 12), "min-0005");
    // An imported name goes to its `let` in the exporting entry.
    let r = check(&mut fixture, &u, pos_of(&text, "#greet(", 2), "min-0003");
    let src3 = fixture.src("min-0003");
    assert_eq!(r["range"]["start"], pos_of(&src3, "greet(name)", 0));

    // @id:label goes to the label in the target entry; a local @label to
    // the label in this entry.
    let (u2, t2, _) = fixture.open("min-0100");
    let r = check(&mut fixture, &u2, pos_of(&t2, "@min-0001:intro", 3), "min-0001");
    let src1 = fixture.src("min-0001");
    assert_eq!(r["range"]["start"], pos_of(&src1, "<intro>", 1));
    let r = fixture.client.request("textDocument/definition", tdp(&u2, pos_of(&t2, "@here", 2))).unwrap();
    assert_eq!(r["uri"], u2.as_str());
    assert_eq!(r["range"]["start"], pos_of(&t2, "<here>", 1));
    fixture.client.shutdown();
}

/// An `@base` entry, which has no file in the project, is still a place to
/// go: its file in the base library (an editor shows it read-only), for the
/// `#import` string and for a name imported from it.
#[test]
fn definition_of_base_entries_and_their_names() {
    let mut fixture = Fixture::new(&[(
        "min-0102",
        "#import \"@base/todo\": todo, overdue\n#show: todo\n#helia.meta(title: [T])\n\n#overdue(\"pending\", none)\n",
    )]);
    let (u, text, _) = fixture.open("min-0102");
    let base = |r: &Value| -> std::path::PathBuf {
        let uri = lsp_types::Url::parse(r["uri"].as_str().unwrap_or_else(|| panic!("a location: {r}"))).unwrap();
        uri.to_file_path().unwrap()
    };
    let r = fixture.client.request("textDocument/definition", tdp(&u, pos_of(&text, "\"@base/todo\"", 3))).unwrap();
    let file = base(&r);
    assert!(file.ends_with("entries/todo.hel") && file.is_file(), "{r}");
    let r = fixture.client.request("textDocument/definition", tdp(&u, pos_of(&text, "#overdue(", 2))).unwrap();
    assert_eq!(base(&r), file, "{r}");
    let src = std::fs::read_to_string(&file).unwrap();
    assert_eq!(r["range"]["start"], pos_of(&src, "overdue(status, due)", 0));
    fixture.client.shutdown();
}

#[test]
fn hover_shows_entry_title_kind_and_metadata() {
    let mut fixture = Fixture::new(&[("min-0101", TODO)]);
    let (u, text, _) = fixture.open("min-0002");
    let t1 = title_in(&fixture.src("min-0001"));
    let r = fixture.client.request("textDocument/hover", tdp(&u, pos_of(&text, "@min-0001", 3))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains(&t1), "{md}");
    assert!(md.contains("`min-0001`"), "{md}");
    assert!(md.contains("note"), "{md}");
    assert!(md.contains("entries/min-0001.hel"), "{md}");
    assert!(md.contains("`author`"), "metadata summary: {md}");

    // A recipe link shows the recipe kind and its fields.
    let t8 = title_in(&fixture.src("min-0008"));
    let r = fixture.client.request("textDocument/hover", tdp(&u, pos_of(&text, "\"min-0008\"", 2))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains(&t8) && md.contains("recipe") && md.contains("`servings`"), "{md}");

    // An imported function: its signature and doc comment.
    let (u3, t3, _) = fixture.open("min-0003");
    let r = fixture.client.request("textDocument/hover", tdp(&u3, pos_of(&t3, "fmt-minutes(m.prep)", 1))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("let fmt-minutes(m)") && md.contains("Minutes as"), "{md}");
    let r = fixture.client.request("textDocument/hover", tdp(&u, pos_of(&text, "#greet(", 2))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("greet(name)") && md.contains("from `min-0003`"), "{md}");

    // A kind field inside helia.meta.
    let (u4, t4, _) = fixture.open("min-0101");
    let r = fixture.client.request("textDocument/hover", tdp(&u4, pos_of(&t4, "status:", 1))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("enum") && md.contains("`pending`"), "{md}");

    // Nothing to say about plain prose.
    let r = fixture.client.request("textDocument/hover", tdp(&u, pos_of(&text, "Whisk", 1))).unwrap();
    assert!(r.is_null());
    fixture.client.shutdown();
}

#[test]
fn completion_of_ids_labels_fields_and_enum_values() {
    let mut fixture = Fixture::new(&[("min-0101", TODO)]);
    let expected = entries_of(&fixture.root.join("entries"));
    let (u, text, _) = fixture.open("min-0002");

    // After `@`: every other entry's ID, titles as detail, ranked by the
    // server (the editor must ask again as the prefix grows).
    let edit = format!("{text}\nAlso @min-00");
    fixture.client.change_full(&u, 2, &edit);
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_at(&edit, edit.len()))).unwrap();
    assert_eq!(r["isIncomplete"], true);
    let got = labels(&r);
    assert!(!got.contains(&"min-0002".to_string()), "the entry being edited is left out");
    for (id, title) in expected.iter().filter(|(id, _)| id != "min-0002") {
        assert!(got.contains(id), "missing {id} in {got:?}");
        assert!(item(&r, id)["detail"].as_str().unwrap().contains(title.as_str()));
    }
    assert!(!got.iter().any(|l| l.starts_with("@base/")), "no base entries after @");
    let e = &item(&r, "min-0001")["textEdit"];
    assert_eq!(e["newText"], "min-0001");
    assert_eq!(e["range"]["start"], pos_at(&edit, edit.len() - "min-00".len()));

    // After `@id:`: the labels of that entry.
    let edit = format!("{text}\nAlso @min-0001:");
    fixture.client.change_full(&u, 3, &edit);
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_at(&edit, edit.len()))).unwrap();
    assert!(labels(&r).contains(&"min-0001:intro".to_string()), "{r}");

    // Inside helia.link("..."), unterminated.
    let edit = format!("{text}\n#helia.link(\"mi");
    fixture.client.change_full(&u, 4, &edit);
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_at(&edit, edit.len()))).unwrap();
    let got = labels(&r);
    assert!(expected.iter().filter(|(id, _)| id != "min-0002").all(|(id, _)| got.contains(id)), "{got:?}");
    // Inside helia.transclude("...") with the string closed.
    let edit = format!("{text}\n#helia.transclude(\"\")\n");
    fixture.client.change_full(&u, 5, &edit);
    let at = edit.len() - 3;
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_at(&edit, at))).unwrap();
    assert!(labels(&r).contains(&"min-0003".to_string()));
    // Imports offer base entries too.
    let edit = format!("#import \"\": x\n{text}");
    fixture.client.change_full(&u, 6, &edit);
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_at(&edit, 9))).unwrap();
    assert!(labels(&r).contains(&"@base/todo".to_string()));

    // helia.meta fields of the applied kind (recipe), inherited note fields
    // included, fields already present excluded.
    let (u5, _, _) = fixture.open("min-0101");
    let recipe = "#import \"min-0003\": recipe\n#show: recipe\n#helia.meta(title: [Waffles], )\n";
    fixture.client.change_full(&u5, 2, recipe);
    let at = recipe.find(", )").unwrap() + 2;
    let r = fixture.client.request("textDocument/completion", tdp(&u5, pos_at(recipe, at))).unwrap();
    let got = labels(&r);
    for f in ["servings", "prep", "cook", "ingredients", "cuisine", "source", "tags", "visibility"] {
        assert!(got.contains(&f.to_string()), "missing field {f}: {got:?}");
    }
    assert!(!got.contains(&"title".to_string()), "present fields are not offered");
    assert_eq!(item(&r, "servings")["textEdit"]["newText"], "servings: ");

    // Enum values of the todo kind's status field.
    fixture.client.change_full(&u5, 3, TODO);
    let values = base_enum("todo", "status");
    let at = TODO.find("\"pending\"").unwrap() + 1;
    let r = fixture.client.request("textDocument/completion", tdp(&u5, pos_at(TODO, at))).unwrap();
    assert_eq!(labels(&r), values);
    let e = &item(&r, &values[1])["textEdit"];
    assert_eq!(e["newText"], values[1].as_str());
    assert_eq!(e["range"]["end"], pos_at(TODO, at + "pending".len()));
    // ... and with no value yet: quoted.
    let empty = TODO.replace("status: \"pending\"", "status: ");
    fixture.client.change_full(&u5, 4, &empty);
    let at = empty.find("status: ").unwrap() + "status: ".len();
    let r = fixture.client.request("textDocument/completion", tdp(&u5, pos_at(&empty, at))).unwrap();
    assert_eq!(item(&r, &values[0])["textEdit"]["newText"], format!("\"{}\"", values[0]));

    // Nothing in plain prose.
    let r = fixture.client.request("textDocument/completion", tdp(&u, pos_of(&edit, "Whisk", 2))).unwrap();
    assert!(r.is_null());
    fixture.client.shutdown();
}

#[test]
fn document_symbols_from_headings_labels_and_lets() {
    let mut fixture = Fixture::new(&[]);
    let (u, text, _) = fixture.open("min-0001");
    let r = fixture.client.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": u } })).unwrap();
    let syms = r.as_array().unwrap();
    // Level-1 headings at the top, level-2 nested, labels under their section.
    let tops: Vec<&str> = syms.iter().map(|s| s["name"].as_str().unwrap()).collect();
    let h1: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with("= "))
        .map(|l| l[2..].split(" <").next().unwrap().trim().to_string())
        .collect();
    assert_eq!(tops, h1);
    let first = &syms[0];
    let kids: Vec<&str> = first["children"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    let h2: Vec<String> = text.lines().filter(|l| l.starts_with("== ")).map(|l| l[3..].trim().to_string()).collect();
    assert!(kids.contains(&"intro"), "{kids:?}");
    for h in &h2 {
        assert!(kids.contains(&h.as_str()), "{h} under the first heading: {kids:?}");
    }
    assert_eq!(first["kind"], 3, "headings are namespaces");

    // Top-level lets of a macro entry.
    let (u3, t3, _) = fixture.open("min-0003");
    let r = fixture.client.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": u3 } })).unwrap();
    let names: Vec<&str> = r.as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    let lets: Vec<&str> =
        t3.lines().filter_map(|l| l.strip_prefix("#let ")).map(|l| l.split(['(', ' ']).next().unwrap()).collect();
    assert_eq!(names, lets);
    let greet = r.as_array().unwrap().iter().find(|s| s["name"] == "greet").unwrap();
    assert_eq!(greet["kind"], 12, "functions");
    fixture.client.shutdown();
}

#[test]
fn formatting_whole_document_and_range() {
    let long = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n";
    let src = format!("{TODO}\nOne\ntwo.\n\n{long}");
    let mut fixture = Fixture::new(&[("min-0102", &src)]);
    let (u, text, _) = fixture.open("min-0102");
    let apply = |r: &Value| {
        let mut t = text.clone();
        let mut es: Vec<&Value> = r.as_array().unwrap().iter().collect();
        es.sort_by_key(|e| (e["range"]["start"]["line"].as_u64(), e["range"]["start"]["character"].as_u64()));
        for e in es.iter().rev() {
            let rg: lsp_types::Range = serde_json::from_value(e["range"].clone()).unwrap();
            helia_lsp::text::apply_change(&mut t, Some(rg), e["newText"].as_str().unwrap());
        }
        t
    };
    let opts = json!({ "tabSize": 2, "insertSpaces": true });
    let r = fixture
        .client
        .request("textDocument/formatting", json!({ "textDocument": { "uri": u }, "options": opts }))
        .unwrap();
    let whole = apply(&r);
    assert!(whole.contains("#helia.meta(\n  title: [Buy flour],\n  status: \"pending\",\n)\n"), "{whole}");
    assert!(whole.contains("One\ntwo."), "fitting paragraphs keep their lines: {whole}");
    assert!(whole.lines().all(|l| l.chars().count() <= 80), "{whole}");

    // A range: only the paragraph it meets, refilled although it fits.
    let line = text.lines().position(|l| l == "two.").unwrap() as u32;
    let range = json!({ "start": { "line": line, "character": 0 }, "end": { "line": line, "character": 0 } });
    let r = fixture
        .client
        .request(
            "textDocument/rangeFormatting",
            json!({ "textDocument": { "uri": u }, "range": range, "options": opts }),
        )
        .unwrap();
    let part = apply(&r);
    assert_eq!(part, text.replace("One\ntwo.", "One two."));
    fixture.client.shutdown();
}

#[test]
fn code_actions_create_entry_and_cycle_enum() {
    let mut fixture = Fixture::new(&[("min-0101", TODO)]);
    let (u, text, _) = fixture.open("min-0001");
    let bad = format!("{text}\nSee @brand-new-entry.\n");
    fixture.client.change_full(&u, 2, &bad);
    let d = fixture.client.diagnostics(&u, Some(2));
    let dl: Vec<Value> = d.into_iter().filter(|d| d["code"] == "E-DANGLING-LINK").collect();
    assert_eq!(dl.len(), 1);
    let r = fixture
        .client
        .request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": u }, "range": dl[0]["range"], "context": { "diagnostics": dl } }),
        )
        .unwrap();
    let a = r.as_array().unwrap().iter().find(|a| a["title"] == "Create entry brand-new-entry").expect("action");
    assert_eq!(a["kind"], "quickfix");
    assert_eq!(a["diagnostics"][0]["code"], "E-DANGLING-LINK");
    let cmd = &a["command"];
    let r = fixture
        .client
        .request("workspace/executeCommand", json!({ "command": cmd["command"], "arguments": cmd["arguments"] }))
        .unwrap();
    let created = fixture.entry("brand-new-entry");
    assert_eq!(r, json!(url(&created).as_str()));
    assert!(std::fs::read_to_string(&created).unwrap().contains("#helia.meta("));
    // The link now resolves.
    let d = fixture.client.diagnostics(&u, Some(2));
    assert!(!codes(&d).contains(&"E-DANGLING-LINK".to_string()), "{d:?}");
    // Existing entries get no create action.
    let r = fixture
        .client
        .request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": u },
                    "range": { "start": pos_of(&bad, "@min-0002", 2), "end": pos_of(&bad, "@min-0002", 2) },
                    "context": { "diagnostics": [] } }),
        )
        .unwrap();
    assert!(r.as_array().unwrap().is_empty(), "{r}");

    // Cycling an enum field in helia.meta.
    let values = base_enum("todo", "status");
    let (u2, t2, _) = fixture.open("min-0101");
    let p = pos_of(&t2, "\"pending\"", 2);
    let r = fixture
        .client
        .request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": u2 }, "range": { "start": p, "end": p }, "context": { "diagnostics": [] } }),
        )
        .unwrap();
    let title = format!("Cycle status to {}", values[1]);
    let a = r.as_array().unwrap().iter().find(|a| a["title"] == title.as_str()).unwrap_or_else(|| panic!("{r}"));
    let edits = &a["edit"]["changes"][u2.as_str()];
    assert_eq!(edits[0]["newText"], format!("\"{}\"", values[1]));
    assert_eq!(edits[0]["range"]["start"], pos_of(&t2, "\"pending\"", 0));
    assert_eq!(edits[0]["range"]["end"], pos_of(&t2, "\"pending\"", 9));
    // The last value wraps around to the first.
    let last = t2.replace("\"pending\"", &format!("\"{}\"", values.last().unwrap()));
    fixture.client.change_full(&u2, 2, &last);
    let p = pos_of(&last, "status:", 1);
    let r = fixture
        .client
        .request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": u2 }, "range": { "start": p, "end": p }, "context": { "diagnostics": [] } }),
        )
        .unwrap();
    assert!(r.as_array().unwrap().iter().any(|a| a["title"] == format!("Cycle status to {}", values[0])), "{r}");
    fixture.client.shutdown();
}

#[test]
fn rename_refuses_because_ids_are_immutable() {
    let mut fixture = Fixture::new(&[]);
    let (u, text, _) = fixture.open("min-0002");
    let p = pos_of(&text, "@min-0001", 3);
    let e = fixture.client.request("textDocument/prepareRename", tdp(&u, p.clone())).unwrap_err();
    assert!(e.message.contains("immutable") && e.message.contains("min-0001"), "{}", e.message);
    let mut params = tdp(&u, p);
    params["newName"] = json!("min-9999");
    let e = fixture.client.request("textDocument/rename", params).unwrap_err();
    assert!(e.message.contains("immutable"), "{}", e.message);
    let e = fixture.client.request("textDocument/rename", {
        let mut p = tdp(&u, pos_of(&text, "Whisk", 1));
        p["newName"] = json!("x");
        p
    });
    assert!(e.is_err());
    fixture.client.shutdown();
}

#[test]
fn quick_then_full_diagnostics_for_the_same_version() {
    let mut fixture = Fixture::new(&[]);
    let (u, text, _) = fixture.open("min-0001");
    let bad = format!("{text}\nSee @min-0002:no-such-label and @gone-entry.\n");
    fixture.client.change_full(&u, 2, &bad);
    // The quick publish (first pass plus the server's link checks) ...
    let quick = fixture.client.diagnostics(&u, Some(2));
    // ... then the full one (both passes) once the editor is idle; both
    // agree on the link diagnostics.
    let full = fixture.client.diagnostics(&u, Some(2));
    for ds in [&quick, &full] {
        let c = codes(ds);
        assert!(c.contains(&"E-DANGLING-LINK".to_string()), "{ds:?}");
        assert!(c.contains(&"E-UNRESOLVED-LABEL".to_string()), "{ds:?}");
    }
    let key = |ds: &[Value]| {
        let mut v: Vec<String> = ds
            .iter()
            .filter(|d| d["code"] == "E-DANGLING-LINK" || d["code"] == "E-UNRESOLVED-LABEL")
            .map(|d| format!("{} {} {}", d["code"], d["message"], d["range"]))
            .collect();
        v.sort();
        v
    };
    assert_eq!(key(&quick), key(&full));
    fixture.client.shutdown();
}
