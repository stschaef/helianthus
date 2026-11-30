;;; helia.el --- Client for the Helianthus compiler -*- lexical-binding: t -*-

;; Copyright (C) 2026 the helia authors
;; SPDX-License-Identifier: 0BSD

;; Author: helia authors
;; Version: 0.1.0
;; Package-Requires: ((emacs "28.1"))
;; Keywords: languages, tools, outlines
;; URL: https://example.invalid/helia

;;; Commentary:

;; A thin Emacs client for `helia', the typst-flavored compiler for linked notes
;; (see docs/manual/).  This package does not parse `.hel' entries itself;
;; every operation that needs to understand project structure is a
;; call to the `helia' daemon's JSON-RPC API (docs/manual/cli.md), or,
;; when no daemon is reachable, to the `helia' CLI.
;;
;; Entry points:
;;  - `helia-mode': major mode for `.hel' files.
;;  - `helia-new', `helia-find', `helia-query', `helia-set-status', `helia-preview',
;;    `helia-insert-link', `helia-backlinks', `helia-todos'.
;;  - `helia-goto-definition' (evil `gd', or `M-.' through xref), in
;;    helia-xref.el.
;;
;; See README.md in this directory for setup and a full command list.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'seq)
(require 'tabulated-list)
(require 'helia-daemon)
(require 'helia-bullets)
(require 'helia-view)
(require 'helia-fill)

(defgroup helia nil
  "Client for the Helianthus compiler."
  :group 'tools
  :prefix "helia-")

;;; Configuration

(defcustom helia-executable "helia"
  "Path to the `helia' executable, used as a fallback when no daemon is reachable."
  :type 'string
  :group 'helia)

(defcustom helia-daemon-socket ".helia/daemon.sock"
  "Location of the helia daemon's Unix socket.

Either a string, interpreted as a path relative to the project
root (or an absolute path if it already is one), or a function
of one argument (the project root) returning the socket path."
  :type '(choice string function)
  :group 'helia)

(defcustom helia-serve-port 1313
  "Port `helia serve' listens on.
Used to build preview URLs when no daemon is reachable."
  :type 'integer
  :group 'helia)

(defcustom helia-pretty-urls nil
  "Whether the project is configured with `pretty-urls = true' (see helia.toml)."
  :type 'boolean
  :group 'helia)

(defcustom helia-todo-statuses '("pending" "in-progress" "done" "cancelled")
  "The todo kind's `status' enum, in schema order (see docs/manual/kinds.md)."
  :type '(repeat string)
  :group 'helia)

(defcustom helia-status-cycle '("pending" "in-progress" "done")
  "The statuses `helia-set-status' cycles through, in order."
  :type '(repeat string)
  :group 'helia)

;;; Root discovery

(defun helia-root (&optional start)
  "Return the nearest ancestor directory of START containing helia.toml.
A directory with only forest.toml (the configuration file's name before
the rename) also counts.  START defaults to `default-directory'.  Return
nil if none is found."
  (let ((dir (locate-dominating-file
              (or start default-directory)
              (lambda (d)
                (or (file-exists-p (expand-file-name "helia.toml" d))
                    (file-exists-p (expand-file-name "forest.toml" d)))))))
    (and dir (expand-file-name dir))))

(defun helia-root-or-error ()
  "Like `helia-root', but signal an error instead of returning nil."
  (or (helia-root) (error "helia: not inside a project (no helia.toml found above %s)" default-directory)))

(defun helia--socket-path (root)
  "Return the daemon socket path for project ROOT, per `helia-daemon-socket'."
  (cond
   ((functionp helia-daemon-socket) (funcall helia-daemon-socket root))
   ((file-name-absolute-p helia-daemon-socket) helia-daemon-socket)
   (t (expand-file-name helia-daemon-socket root))))

(defun helia-daemon-reachable-p (root)
  "Return non-nil if a daemon is reachable for project ROOT."
  (helia-daemon-available-p (helia--socket-path root)))

;;; Small helpers over plists (all JSON, from either transport, decodes to
;;; keyword-keyed plists)

(defun helia--plist-keys (plist)
  "Return the keys of PLIST in order."
  (let (keys)
    (while plist
      (push (car plist) keys)
      (setq plist (cddr plist)))
    (nreverse keys)))

(defun helia--entry-ref-p (value)
  "Return non-nil if VALUE looks like a query-result entry-ref cell.
That is, a plist (a cons whose car is a keyword) with an :id key."
  (and (consp value) (keywordp (car value)) (plist-member value :id)))

(defun helia--display-text (value)
  "Render VALUE (a scalar, or content as a string) for display."
  (cond
   ((null value) "")
   ((stringp value) value)
   ((helia--entry-ref-p value) (or (plist-get value :title) (plist-get value :id)))
   ((numberp value) (number-to-string value))
   ((eq value :json-false) "false")
   ((eq value t) "true")
   (t (format "%s" value))))

;;; Transport: JSON-RPC to the daemon, or the CLI as a fallback

(defun helia--rpc (root method &optional params)
  "Call METHOD/PARAMS against the daemon serving project ROOT."
  (helia-daemon-request (helia--socket-path root) method params))

(defun helia--cli-buffer (root args)
  "Run `helia' with ARGS in ROOT, returning its stdout as a buffer string.
Signal an error, including stderr, if `helia' exits nonzero."
  (let ((default-directory root)
        (err-file (make-temp-file "helia-err")))
    (unwind-protect
        (with-temp-buffer
          (let ((status (apply #'call-process helia-executable nil (list t err-file) nil args)))
            (if (zerop status)
                (buffer-string)
              (error "helia: `%s %s' failed (%s): %s"
                     helia-executable (string-join args " ") status
                     (with-temp-buffer (insert-file-contents err-file) (buffer-string))))))
      (ignore-errors (delete-file err-file)))))

(defun helia--cli (root &rest args)
  "Run `helia' with ARGS in ROOT and return trimmed stdout."
  (string-trim (helia--cli-buffer root args)))

(defun helia--cli-json (root &rest args)
  "Run `helia' with ARGS in ROOT and parse stdout as JSON."
  (let ((text (helia--cli-buffer root args)))
    (if (string-empty-p (string-trim text))
        nil
      (json-parse-string text :object-type 'plist :array-type 'list
                          :null-object nil :false-object :json-false))))

;;; Kinds, entries, queries: daemon-first, CLI fallback

(defun helia--kinds-list (root)
  "Return the project's kinds (`kinds.list'), erroring without a daemon.
There is no CLI equivalent of `kinds.list' in docs/manual/cli.md, so
callers should degrade gracefully when this signals."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "kinds.list")
    (error "helia: listing kinds requires a running daemon (`helia daemon')")))

(defun helia--entries-list (root)
  "Return the project's entries: a list of plists with :id, :title, :kind."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "entries.list")
    (helia--entries-list-via-cli root)))

(defconst helia--entries-list-program
  "?Id, ?Title, ?Kind -:\n  entry ?Id,\n  title ?Id ?Title,\n  kind ?Id ?Kind"
  "Datalog program approximating `entries.list' via `helia query' with no daemon.")

(defun helia--entries-list-via-cli (root)
  "CLI fallback for `helia--entries-list'."
  (mapcar (lambda (row)
            (list :id (helia--display-text (plist-get row :Id))
                  :title (helia--display-text (plist-get row :Title))
                  :kind (helia--display-text (plist-get row :Kind))))
          (helia--cli-json root "query" helia--entries-list-program "--json")))

(defun helia--entry-display (entry)
  "Format ENTRY (a plist with :id/:title/:kind) as \"title — id [kind]\"."
  (format "%s — %s [%s]"
          (helia--display-text (plist-get entry :title))
          (plist-get entry :id)
          (or (helia--display-text (plist-get entry :kind)) "?")))

(defun helia--completing-read-entry (entries prompt)
  "Run `completing-read' with PROMPT over ENTRIES, returning the chosen plist."
  (if (null entries)
      (error "helia: no entries found")
    (let* ((alist (mapcar (lambda (e) (cons (helia--entry-display e) e)) entries))
           (choice (completing-read prompt alist nil t)))
      (cdr (assoc choice alist)))))

(defun helia--completing-read-entry-id (root prompt)
  "Read an entry ID from the entries of project ROOT with PROMPT."
  (plist-get (helia--completing-read-entry (helia--entries-list root) prompt) :id))

(defun helia--entry-path (root id &optional entry)
  "Return the file path for entry ID in project ROOT.
Prefers a :path field on ENTRY when present (in case a future
daemon/CLI version supplies one); otherwise finds the file by
searching ROOT for a file named ID.hel (or the legacy ID.fx), since
entry IDs are filename stems (docs/manual/concepts.md)."
  (or (and entry (plist-get entry :path)
           (expand-file-name (plist-get entry :path) root))
      (car (directory-files-recursively
            root (concat "\\`" (regexp-quote id) "\\.\\(?:hel\\|fx\\)\\'")))
      (error "helia: could not locate a file for entry `%s' under %s" id root)))

(defun helia--query-run (root program &optional shape)
  "Run datalog PROGRAM (optionally typed by SHAPE) against project ROOT."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "query.run" (list (cons "program" program) (cons "shape" shape)))
    (helia--cli-json root "query" program "--json")))

(defun helia--entry-get (root id)
  "Return entry.get(ID) for project ROOT: source text and parsed metadata."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "entry.get" (list (cons "id" id)))
    (list :id id :meta (list :status (let ((s (helia--cli root "get" id "status")))
                                        (unless (string-empty-p s) s))))))

(defun helia--entry-set (root id field value)
  "Set FIELD to VALUE on entry ID in project ROOT."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "entry.set" (list (cons "id" id) (cons "field" field) (cons "value" value)))
    (helia--cli root "set" id field value)))

(defun helia--entry-create (root kind skeleton fields)
  "Create a new entry of KIND (with SKELETON and FIELDS) in project ROOT.
FIELDS is an alist of string field name to string value; the
\"title\" key, if present, becomes the CLI's `--title' flag.
Return a plist with at least :path, and optionally :cursor."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "entry.create"
               (list (cons "kind" kind) (cons "skeleton" skeleton) (cons "fields" fields)))
    (helia--entry-create-via-cli root kind skeleton fields)))

(defun helia--entry-create-via-cli (root kind skeleton fields)
  "CLI fallback for `helia--entry-create'."
  (let* ((title (cdr (assoc "title" fields)))
         (rest (seq-remove (lambda (kv) (equal (car kv) "title")) fields))
         (args (append (list "new" "--kind" kind)
                        (when (and skeleton (not (string-empty-p skeleton)))
                          (list "--skeleton" skeleton))
                        (when title (list "--title" title))
                        (apply #'append
                               (mapcar (lambda (kv) (list "--field" (format "%s=%s" (car kv) (cdr kv))))
                                       rest))
                        (list "--print-path"))))
    (list :path (apply #'helia--cli root args))))

(defun helia--entry-render (root id)
  "Return rendered body HTML for entry ID in project ROOT (`entry.render')."
  (if (helia-daemon-reachable-p root)
      (let ((result (helia--rpc root "entry.render" (list (cons "id" id)))))
        (cond ((stringp result) result)
              ((plist-get result :html) (plist-get result :html))
              (t (error "helia: unexpected entry.render result: %S" result))))
    (error "helia: previewing rendered HTML requires a running daemon (`helia daemon')")))

(defun helia--entry-backlinks (root id)
  "Return backlinks to entry ID in project ROOT, normalized to a list of plists."
  (helia--normalize-backlink-rows
   (if (helia-daemon-reachable-p root)
       (helia--rpc root "entry.backlinks" (list (cons "id" id)))
     (helia--cli-json root "query"
                   (format "?From -:\n  backlink %S ?From" id)
                   "--json"))))

(defun helia--normalize-backlink-rows (rows)
  "Normalize ROWS from `entry.backlinks' or its query fallback into row plists."
  (mapcar (lambda (r)
            (cond
             ((stringp r) (list :from (list :id r)))
             ((helia--entry-ref-p r) (list :from r))
             (t r)))
          rows))

;;; helia-new

(defun helia--kind-name (kind-spec)
  "Return the name of KIND-SPEC, a plist from `kinds.list'."
  (plist-get kind-spec :name))

(defun helia--kind-skeleton-names (kind-spec)
  "Return the skeleton names declared on KIND-SPEC."
  (mapcar (lambda (k) (substring (symbol-name k) 1))
          (helia--plist-keys (plist-get kind-spec :skeletons))))

(defun helia--goto-cursor (result)
  "Move point to the cursor position reported in RESULT, else end of buffer.
RESULT may report :cursor as a byte offset into the file (number), a
plist with :offset, or a plist with :line/:column.  When RESULT
reports no cursor at all, fall back to a literal `$CURSOR'
marker left unresolved in the skeleton, and failing that, the
end of the buffer, per docs/manual/kinds.md."
  (let ((cursor (plist-get result :cursor)))
    (cond
     ((numberp cursor) (goto-char (or (byte-to-position (1+ cursor)) (point-max))))
     ((and (consp cursor) (plist-get cursor :offset))
      (goto-char (or (byte-to-position (1+ (plist-get cursor :offset))) (point-max))))
     ((and (consp cursor) (plist-get cursor :line))
      (goto-char (point-min))
      (forward-line (1- (plist-get cursor :line)))
      (when (plist-get cursor :column) (forward-char (plist-get cursor :column))))
     (t
      (goto-char (point-min))
      (if (search-forward "$CURSOR" nil t)
          (replace-match "")
        (goto-char (point-max)))))))

;;;###autoload
(defun helia-new ()
  "Create a new helia entry and visit it.
Prompts for a kind (completing over `kinds.list' when a daemon
is reachable, else a free-form kind name), a skeleton, and a
title."
  (interactive)
  (let* ((root (helia-root-or-error))
         (kinds (condition-case nil (helia--kinds-list root) (error nil)))
         (kind (if kinds
                   (completing-read "Kind: " (mapcar #'helia--kind-name kinds) nil t)
                 (read-string "Kind: ")))
         (kind-spec (and kinds (seq-find (lambda (k) (equal (helia--kind-name k) kind)) kinds)))
         (skeleton-names (and kind-spec (helia--kind-skeleton-names kind-spec)))
         (skeleton (cond
                    (skeleton-names
                     (completing-read "Skeleton: " skeleton-names nil t nil nil
                                       (car (member "default" skeleton-names))))
                    (t (let ((s (read-string "Skeleton (blank for default): ")))
                         (unless (string-empty-p s) s)))))
         (title (read-string "Title: "))
         (result (helia--entry-create root kind skeleton (list (cons "title" title))))
         (path (or (plist-get result :path) (error "helia: entry.create returned no path"))))
    (find-file path)
    (helia--goto-cursor result)))

;;;###autoload
(defun helia-find ()
  "Find and visit a helia entry, completing over `entries.list'."
  (interactive)
  (let* ((root (helia-root-or-error))
         (entry (helia--completing-read-entry (helia--entries-list root) "Find entry: "))
         (path (helia--entry-path root (plist-get entry :id) entry)))
    (find-file path)))

;;; helia-query

(defvar helia-query-edit-mode-map
  (let ((m (make-sparse-keymap)))
    (define-key m (kbd "C-c C-c") #'helia-query-edit-run)
    (define-key m (kbd "C-c C-k") #'helia-query-edit-abort)
    m)
  "Keymap for `helia-query-edit-mode'.")

(define-derived-mode helia-query-edit-mode fundamental-mode "Helia-Query-Edit"
  "Mode for editing a Datalog program before running it with `helia-query'.
\\{helia-query-edit-mode-map}")

(defvar-local helia-query-edit--callback nil
  "Function of one argument (the program text) called by `helia-query-edit-run'.")

(defun helia-query-edit-run ()
  "Run the query program in the current `helia-query-edit-mode' buffer."
  (interactive)
  (let ((program (buffer-string))
        (callback helia-query-edit--callback))
    (kill-buffer)
    (funcall callback program)))

(defun helia-query-edit-abort ()
  "Abort editing a query program."
  (interactive)
  (kill-buffer))

(defun helia--query-rows-to-tabulated (rows)
  "Convert query ROWS (a list of plists) into (FORMAT . ENTRIES).
The result is suitable for `tabulated-list-mode'.  FORMAT is a
`tabulated-list-format' vector derived from the keys
of the first row; ENTRIES is a `tabulated-list-entries' list
whose ID is the original row plist, so a display function can
recover structured (e.g. entry-ref) values."
  (if (null rows)
      (cons [("Result" 60 t)] nil)
    (let* ((keys (helia--plist-keys (car rows)))
           (format (vconcat (mapcar (lambda (k) (list (substring (symbol-name k) 1) 24 t)) keys)))
           (entries (mapcar (lambda (row)
                               (list row
                                     (vconcat (mapcar (lambda (k) (helia--display-text (plist-get row k)))
                                                       keys))))
                             rows)))
      (cons format entries))))

(defun helia--row-entry-ref (row)
  "Return the entry id referenced by ROW (a query-result plist), or nil."
  (catch 'found
    (dolist (key (helia--plist-keys row))
      (let ((value (plist-get row key)))
        (when (helia--entry-ref-p value)
          (throw 'found (plist-get value :id)))))
    nil))

(defvar helia-rows-mode-map
  (let ((m (make-sparse-keymap)))
    (set-keymap-parent m tabulated-list-mode-map)
    (define-key m (kbd "RET") #'helia-rows-preview-entry)
    (define-key m (kbd "C-<return>") #'helia-rows-visit-entry)
    m)
  "Keymap for `helia-rows-mode'.")

(define-derived-mode helia-rows-mode tabulated-list-mode "Helia-Rows"
  "Major mode for rows from `helia-query', `helia-backlinks', `helia-todos'."
  (setq tabulated-list-padding 2))

(defun helia-rows-preview-entry ()
  "Preview the entry referenced by the row at point, browsable in turn.
Without a daemon, visit its source instead."
  (interactive)
  (let ((row (tabulated-list-get-id))
        (root (helia-root-or-error)))
    (if-let* ((id (helia--row-entry-ref row)))
        (if (helia-daemon-reachable-p root)
            (helia-view-entry root id)
          (find-file (helia--entry-path root id)))
      (user-error "helia: no entry reference in this row"))))

(defun helia-rows-visit-entry ()
  "Visit the entry referenced by the row at point, if any."
  (interactive)
  (let ((row (tabulated-list-get-id)))
    (if-let* ((id (helia--row-entry-ref row)))
        (find-file (helia--entry-path (helia-root-or-error) id))
      (user-error "helia: no entry reference in this row"))))

(defvar evil-normal-state-modes)
(declare-function evil-define-key* "evil-core")

(with-eval-after-load 'evil
  (add-to-list 'evil-normal-state-modes 'helia-rows-mode)
  (evil-define-key* 'normal helia-rows-mode-map
    (kbd "RET") #'helia-rows-preview-entry
    (kbd "C-<return>") #'helia-rows-visit-entry
    "q" #'quit-window))

(defun helia--show-rows (rows bufname)
  "Display ROWS in a `helia-rows-mode' buffer named BUFNAME."
  (let* ((conv (helia--query-rows-to-tabulated rows))
         (buf (get-buffer-create bufname)))
    (with-current-buffer buf
      (helia-rows-mode)
      (setq tabulated-list-format (car conv))
      (setq tabulated-list-entries (cdr conv))
      (tabulated-list-init-header)
      (tabulated-list-print))
    (pop-to-buffer buf)))

(defun helia--run-query (root program)
  "Run PROGRAM against project ROOT and display the rows."
  (helia--show-rows (helia--query-run root program)
                 (format "*helia-query: %s*" (truncate-string-to-width (string-trim program) 30 nil nil t))))

;;;###autoload
(defun helia-query (&optional program)
  "Run a Datalog PROGRAM and show the results in a table.
Interactively: run the active region if there is one, else pop
up an editing buffer (`helia-query-edit-mode'), submit with
\\`C-c C-c'."
  (interactive)
  (let ((root (helia-root-or-error)))
    (cond
     (program (helia--run-query root program))
     ((use-region-p) (helia--run-query root (buffer-substring-no-properties (region-beginning) (region-end))))
     (t
      (let ((buf (generate-new-buffer "*helia-query-input*")))
        (pop-to-buffer buf)
        (helia-query-edit-mode)
        (insert "?X -:\n  entry ?X\nlimit 20")
        (setq helia-query-edit--callback (lambda (p) (helia--run-query root p)))
        (message "Edit the Datalog program, then `C-c C-c' to run it"))))))

;;; helia-set-status

(defun helia--current-entry-id ()
  "Return the entry ID of the file visited by the current buffer, or nil."
  (and buffer-file-name
       (string-match-p "\\.\\(?:hel\\|fx\\)\\'" buffer-file-name)
       (file-name-base buffer-file-name)))

(defun helia--next-status (current)
  "Return the status after CURRENT in `helia-status-cycle', wrapping around.
An unrecognized or nil CURRENT maps to the first entry of the cycle."
  (let ((idx (or (seq-position helia-status-cycle current) -1)))
    (nth (mod (1+ idx) (length helia-status-cycle)) helia-status-cycle)))

(defun helia--entry-status (root id)
  "Return the current `status' field of entry ID in project ROOT."
  (or (plist-get (plist-get (helia--entry-get root id) :meta) :status)
      "pending"))

;;;###autoload
(defun helia-set-status (&optional id)
  "Cycle the `status' field of entry ID (default: current buffer's entry).
Cycles through `helia-status-cycle' (pending -> in-progress -> done
by default) via `entry.set'."
  (interactive)
  (let* ((root (helia-root-or-error))
         (id (or id (helia--current-entry-id) (helia--completing-read-entry-id root "Set status of: ")))
         (current (helia--entry-status root id))
         (next (helia--next-status current)))
    (helia--entry-set root id "status" next)
    (message "helia: %s status: %s -> %s" id current next)
    (when (and buffer-file-name
               (equal (file-name-base buffer-file-name) id)
               (not (buffer-modified-p)))
      (revert-buffer t t t))))

;;; helia-preview

(defun helia--preview-url (id)
  "Return the `helia serve' URL for ID, per `helia-serve-port'/`helia-pretty-urls'."
  (format "http://localhost:%d/%s%s" helia-serve-port id (if helia-pretty-urls "/" ".html")))

;;;###autoload
(defun helia-preview (&optional id)
  "Preview entry ID (default: current buffer's entry).
Uses `entry.render' over the daemon when one is reachable, shown in
a browsable `helia-view-mode' buffer (RET follows links, authors,
tags, ...); otherwise opens the `helia serve' URL in a browser."
  (interactive)
  (let* ((root (helia-root-or-error))
         (id (or id (helia--current-entry-id) (helia--completing-read-entry-id root "Preview: "))))
    (if (helia-daemon-reachable-p root)
        (helia-view-entry root id)
      (browse-url (helia--preview-url id)))))

;;; helia-insert-link

;;;###autoload
(defun helia-insert-link ()
  "Insert a link (`@id') to an entry chosen by completion."
  (interactive)
  (let* ((root (helia-root-or-error))
         (entry (helia--completing-read-entry (helia--entries-list root) "Link to: ")))
    (insert "@" (plist-get entry :id))))

;;; helia-backlinks

;;;###autoload
(defun helia-backlinks (&optional id)
  "List backlinks to entry ID (default: current buffer's entry)."
  (interactive)
  (let* ((root (helia-root-or-error))
         (id (or id (helia--current-entry-id) (helia--completing-read-entry-id root "Backlinks of: "))))
    (helia--show-rows (helia--entry-backlinks root id) (format "*helia-backlinks: %s*" id))))

;;; helia-todos

(defconst helia--todos-program
  "?X, ?Due -:\n  todo ?X \"pending\" ?Due\norder by ?Due\nlimit 50"
  "Datalog program used by `helia-todos' (see docs/manual/facts-and-queries.md).")

;;;###autoload
(defun helia-todos ()
  "Show pending todos, ordered by due date, in a table."
  (interactive)
  (let ((root (helia-root-or-error)))
    (helia--show-rows (helia--query-run root helia--todos-program) "*helia-todos*")))

;;; Major mode

(defvar helia-mode-font-lock-keywords
  '(("^=+.*$" . font-lock-function-name-face)
    ("^```.*$" . font-lock-comment-face)
    ("#[[:alpha:]_][[:alnum:]_.]*" . font-lock-keyword-face)
    ("\\$[^$\n]*\\$" . font-lock-string-face)
    ("`[^`\n]*`" . font-lock-constant-face))
  "Basic fallback font-lock rules for `helia-mode' when no typst mode is available.")

(eval-and-compile
  (defun helia--parent-mode ()
    "Return the best available parent major mode for `helia-mode'."
    (require 'typst-ts-mode nil t)
    (require 'typst-mode nil t)
    (cond
     ;; typst-ts-mode refuses to start without the grammar, which would
     ;; leave .hel buffers in fundamental-mode: require it to be loadable.
     ((and (fboundp 'typst-ts-mode) (fboundp 'treesit-ready-p) (treesit-ready-p 'typst t))
      'typst-ts-mode)
     ((fboundp 'typst-mode) 'typst-mode)
     (t 'prog-mode))))

;; `define-derived-mode' takes its PARENT argument unevaluated, so the
;; typst-mode feature check has to happen at macro-expansion time (i.e. at
;; byte-compile time, or at load time when this file is not compiled).
(defmacro helia--define-mode ()
  `(define-derived-mode helia-mode ,(helia--parent-mode) "Helia"
     "Major mode for editing Helianthus project entries.
Derived from `typst-ts-mode' or `typst-mode' when either is
available, else from `prog-mode'.

\\{helia-mode-map}"
     (font-lock-add-keywords nil helia-mode-font-lock-keywords)
     (helia-fill-setup)))

(helia--define-mode)

(add-hook 'helia-mode-hook #'helia-bullets-mode)
(add-hook 'helia-mode-hook #'auto-fill-mode)

(define-key helia-mode-map (kbd "C-c C-n") #'helia-new)
(define-key helia-mode-map (kbd "C-c C-f") #'helia-find)
(define-key helia-mode-map (kbd "C-c C-q") #'helia-query)
(define-key helia-mode-map (kbd "C-c C-s") #'helia-set-status)
(define-key helia-mode-map (kbd "C-c C-p") #'helia-preview)
(define-key helia-mode-map (kbd "C-c C-l") #'helia-insert-link)
(define-key helia-mode-map (kbd "C-c C-b") #'helia-backlinks)
(define-key helia-mode-map (kbd "C-c C-t") #'helia-todos)
;; Emacs 30's `prog-mode-map' binds M-q to `prog-fill-reindent-defun', which
;; re-indents rather than fills outside comments.
(define-key helia-mode-map (kbd "M-q") #'helia-fill-paragraph)

;;; Fragment previews (helia-preview.el, loaded on first use)

(autoload 'helia-preview-dwim "helia-preview" "Toggle fragment previews, like `org-latex-preview'." t)
(autoload 'helia-preview-buffer "helia-preview" "Preview every fragment of the buffer." t)
(autoload 'helia-preview-region "helia-preview" "Preview the fragments in the region." t)
(autoload 'helia-preview-fragment-at-point "helia-preview" "Preview the fragment at point." t)
(autoload 'helia-preview-clear "helia-preview" "Remove fragment previews." t)
(autoload 'helia-preview-auto-mode "helia-preview" "Keep fragment previews up to date while editing." t)

(define-key helia-mode-map (kbd "C-c C-x C-l") #'helia-preview-dwim)
(define-key helia-mode-map (kbd "C-c C-x C-b") #'helia-preview-buffer)
(define-key helia-mode-map (kbd "C-c C-x C-c") #'helia-preview-clear)
(define-key helia-mode-map (kbd "C-c C-x C-a") #'helia-preview-auto-mode)

;;; Actions (helia-actions.el, loaded on first use)

(autoload 'helia-run-action "helia-actions" "Run a project action, previewing its edits." t)
(autoload 'helia-action-list "helia-actions" "Show the project's actions." t)

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.\\(?:hel\\|fx\\)\\'" . helia-mode))

;;; eglot: `helia lsp' (helia-complete.el registers and starts it)

(provide 'helia)

(require 'helia-babel)
(require 'helia-complete)
(require 'helia-crypt)
(require 'helia-structure)
(require 'helia-xref)

;;; helia.el ends here
