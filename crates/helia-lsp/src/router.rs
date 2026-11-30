//! The router: a thread between the client and the server that answers
//! completions itself. The server is single-threaded and compiling (an
//! edit, diagnostics) can take a while; a completion asked for meanwhile
//! would wait. The router keeps its own copy of the open documents from the
//! edit notifications, answers the completions the shared snapshot can
//! answer (entry IDs, link schemes, tags) at once, and passes every other
//! message on to the server, in order.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use camino::Utf8PathBuf;
use crossbeam_channel::{Receiver, Sender};
use lsp_server::{Message, Request, Response};
use lsp_types as lt;
use lsp_types::Url;
use typst_syntax::SyntaxNode;

use crate::complete::{self, Shared, View};
use crate::syntax;
use crate::text::{LineIndex, apply_change};

/// An open document, as the router mirrors it.
struct Mirror {
    text: String,
    index: LineIndex,
    tree: SyntaxNode,
    path: Option<Utf8PathBuf>,
}

impl Mirror {
    fn new(text: String, url: &Url) -> Mirror {
        let path = url.to_file_path().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok());
        let index = LineIndex::new(&text);
        let tree = syntax::parse(&text);
        Mirror { text, index, tree, path }
    }
    fn refresh(&mut self) {
        self.index = LineIndex::new(&self.text);
        self.tree = syntax::parse(&self.text);
    }
}

/// Start the router on the client's messages; the server reads the
/// returned channel instead.
pub(crate) fn spawn(
    from_client: Receiver<Message>,
    to_client: Sender<Message>,
    shared: Arc<Shared>,
) -> (Receiver<Message>, JoinHandle<()>) {
    let (to_server, inbox) = crossbeam_channel::unbounded();
    let handle = std::thread::spawn(move || {
        let mut docs: HashMap<Url, Mirror> = HashMap::new();
        for msg in from_client {
            match &msg {
                Message::Notification(n) => {
                    track(&mut docs, &n.method, &n.params);
                    let exit = n.method == "exit";
                    if to_server.send(msg).is_err() || exit {
                        return;
                    }
                    continue;
                }
                Message::Request(req) if req.method == "textDocument/completion" => {
                    if let Some(resp) = answer(&docs, &shared, req) {
                        if to_client.send(resp.into()).is_err() {
                            return;
                        }
                        continue;
                    }
                }
                _ => {}
            }
            if to_server.send(msg).is_err() {
                return;
            }
        }
    });
    (inbox, handle)
}

/// Keep `docs` in step with the client's document notifications.
fn track(docs: &mut HashMap<Url, Mirror>, method: &str, params: &serde_json::Value) {
    match method {
        "textDocument/didOpen" => {
            if let Ok(q) = serde_json::from_value::<lt::DidOpenTextDocumentParams>(params.clone()) {
                let url = q.text_document.uri;
                docs.insert(url.clone(), Mirror::new(q.text_document.text, &url));
            }
        }
        "textDocument/didChange" => {
            if let Ok(q) = serde_json::from_value::<lt::DidChangeTextDocumentParams>(params.clone())
                && let Some(d) = docs.get_mut(&q.text_document.uri)
            {
                for c in q.content_changes {
                    apply_change(&mut d.text, c.range, &c.text);
                }
                d.refresh();
            }
        }
        "textDocument/didSave" => {
            if let Ok(q) = serde_json::from_value::<lt::DidSaveTextDocumentParams>(params.clone())
                && let (Some(t), Some(d)) = (q.text, docs.get_mut(&q.text_document.uri))
            {
                d.text = t;
                d.refresh();
            }
        }
        "textDocument/didClose" => {
            if let Ok(q) = serde_json::from_value::<lt::DidCloseTextDocumentParams>(params.clone()) {
                docs.remove(&q.text_document.uri);
            }
        }
        _ => {}
    }
}

/// The response to a completion request, when the snapshot answers it.
fn answer(docs: &HashMap<Url, Mirror>, shared: &Shared, req: &Request) -> Option<Response> {
    let q: lt::CompletionParams = serde_json::from_value(req.params.clone()).ok()?;
    let d = docs.get(&q.text_document_position.text_document.uri)?;
    let snap = shared.get()?;
    let off = d.index.offset(&d.text, q.text_document_position.position);
    let ctx = syntax::completion_ctx(&d.text, &d.tree, off)?;
    // An entry's ID is its file name stem.
    let id = d.path.as_deref().and_then(|p| p.file_stem());
    let view = View { text: &d.text, tree: &d.tree, index: &d.index, path: d.path.as_deref(), id };
    let list = complete::answer(&view, off, &ctx, &snap)?;
    Some(Response::new_ok(req.id.clone(), lt::CompletionResponse::List(list)))
}
