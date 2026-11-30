//! Integration with the Emacs client (`clients/emacs`): `emacs --batch`
//! loads `helia.el` and calls its daemon-backed accessors against a real
//! daemon on a temp copy of `fixtures/minimal`. Skipped when `emacs` is
//! not installed.
//!
//! Only the default newline framing is exercised: the client's
//! `content-length` framing does not work against any server yet (its
//! process uses the `utf-8` coding system, whose end-of-line detection turns
//! the `\r\n\r\n` header terminator into `\n\n`, and it compares the
//! header's byte count with a character count); see the report in
//! `crates/helia-daemon/README.md`.

use crate::common;

use std::collections::BTreeMap;
use std::process::Command;

use common::*;
use helia_daemon::DaemonOptions;

const SCRIPT: &str = r#"
(setq debug-on-error nil)
(add-to-list 'load-path (getenv "HELIA_EL_DIR"))
(require 'helia)
(defun out (k v) (princ (format "%s\t%S\n" k v)))
(let* ((root (file-name-as-directory (getenv "HELIA_ROOT"))))
  (out "reachable" (and (helia-daemon-reachable-p root) t))
  ;; entries.list: id/title/kind, and path preferred by helia--entry-path.
  (let* ((entries (helia--entries-list root))
         (e7 (seq-find (lambda (e) (equal (plist-get e :id) "min-0007")) entries)))
    (out "entries" (length entries))
    (out "display" (helia--entry-display e7))
    (out "entry-path" (file-relative-name (helia--entry-path root "min-0007" e7) root)))
  ;; kinds.list: names and skeleton names.
  (let* ((kinds (helia--kinds-list root))
         (note (seq-find (lambda (k) (equal (helia--kind-name k) "note")) kinds)))
    (out "has-note" (and note t))
    (out "has-todo" (and (seq-find (lambda (k) (equal (helia--kind-name k) "todo")) kinds) t))
    (out "note-skeletons" (helia--kind-skeleton-names note)))
  ;; entry.create as helia-new sends it (nil skeleton, title in fields), then
  ;; the cursor placement helia-new does.
  (let* ((res (helia--entry-create root "note" nil (list (cons "title" "From Emacs"))))
         (path (plist-get res :path))
         (id (file-name-base path)))
    (out "created-id" id)
    (out "created-exists" (file-exists-p path))
    (with-temp-buffer
      (insert-file-contents path)
      (helia--goto-cursor res)
      (out "has-title" (and (save-excursion (goto-char (point-min)) (search-forward "From Emacs" nil t)) t))
      (out "cursor-after-meta" (> (point) (save-excursion (goto-char (point-min)) (search-forward ")" nil t)))))
    ;; helia-set-status: read the status through entry.get, cycle, write.
    (out "status-before" (helia--entry-status root id))
    (helia--entry-set root id "status" (helia--next-status (helia--entry-status root id)))
    (out "status-after" (helia--entry-status root id))
    (with-temp-buffer
      (insert-file-contents path)
      (out "file-has-status" (and (search-forward "status: \"in-progress\"" nil t) t))))
  ;; query.run (shape nil is encoded as {}), entry-ref cells.
  (let* ((rows (helia--query-run root "?X, ?T -: tag ?X \"math\", title ?X ?T\norder by ?X"))
         (conv (helia--query-rows-to-tabulated rows)))
    (out "rows" (length rows))
    (out "row-entry-ref" (helia--row-entry-ref (car rows)))
    (out "row-display" (aref (cadr (car (cdr conv))) 0)))
  ;; entry.render and entry.backlinks.
  (out "render-html" (and (string-match-p "<" (helia--entry-render root "min-0007")) t))
  (let ((bl (helia--entry-backlinks root "min-0001")))
    (out "backlink-rows-ok" (seq-every-p (lambda (r) (stringp (plist-get (plist-get r :from) :id))) bl)))
  (out "done" t))
"#;

#[test]
fn emacs_client_against_a_real_daemon() {
    if Command::new("emacs").arg("--version").output().is_err() {
        eprintln!("emacs not installed; skipping");
        return;
    }
    let t = start("minimal", DaemonOptions::default());
    let el_dir = helia_testing::workspace_root().join("clients/emacs");
    let script = t.root.join("helia-test-script.el");
    std::fs::write(&script, SCRIPT).unwrap();
    let out = Command::new("emacs")
        .args(["-Q", "--batch", "-l", script.as_str()])
        .env("HELIA_EL_DIR", el_dir.as_str())
        .env("HELIA_ROOT", t.root.as_str())
        .current_dir(&t.root)
        .output()
        .expect("run emacs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "emacs failed:\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let kv: BTreeMap<&str, &str> = stdout.lines().filter_map(|l| l.split_once('\t')).collect();
    let get = |k: &str| *kv.get(k).unwrap_or_else(|| panic!("no `{k}` in output:\n{stdout}\nstderr:\n{stderr}"));
    assert_eq!(get("done"), "t");
    assert_eq!(get("reachable"), "t");
    assert!(get("entries").parse::<usize>().unwrap() >= 9);
    assert_eq!(get("display"), "\"The mathematics of pancakes — min-0007 [note]\"");
    assert_eq!(get("entry-path"), "\"entries/min-0007.hel\"");
    assert_eq!(get("has-note"), "t");
    assert_eq!(get("has-todo"), "t");
    assert!(get("note-skeletons").contains("\"default\"") || get("note-skeletons") == "nil");
    assert_eq!(get("created-id"), "\"min-000A\"");
    assert_eq!(get("created-exists"), "t");
    assert_eq!(get("has-title"), "t");
    assert_eq!(get("cursor-after-meta"), "t");
    assert_eq!(get("status-before"), "\"pending\"");
    assert_eq!(get("status-after"), "\"in-progress\"");
    assert_eq!(get("file-has-status"), "t");
    assert!(get("rows").parse::<usize>().unwrap() >= 1);
    assert_eq!(get("row-entry-ref"), "\"min-0007\"");
    assert_eq!(get("row-display"), "\"The mathematics of pancakes\"");
    assert_eq!(get("render-html"), "t");
    assert_eq!(get("backlink-rows-ok"), "t");
}
