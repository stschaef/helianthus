;;; helia-xref.el --- Go to definition in helia entries -*- lexical-binding: t; -*-

;; An xref backend for `helia-mode', so `M-.' (and `helia-goto-definition',
;; evil's `gd') jump from
;;
;;   `@id', `@id:label'              -> that entry (at `<label>')
;;   `@label', `@:label'             -> `<label>' in this entry
;;   "id" in `helia.link(..)', `helia.transclude(..)', `#import'
;;                                   -> that entry (`"id:label"' at the label)
;;   a name bound by `#let'          -> the `#let NAME' line, in this entry or
;;                                      in the entry an `#import' takes it from
;;
;; `helia lsp' answers textDocument/definition for the same cases, so when
;; eglot manages the buffer its backend (which runs first) is used, and
;; `helia-goto-definition' falls back on this one when eglot finds nothing
;; (e.g. names imported from `@base' entries, which have no project file:
;; those are shown from the daemon's `entry.get' source, read-only).

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'xref)
(require 'helia)

;;; Entry sources

(defun helia--entry-source (root id)
  "Where the source of entry ID in project ROOT is, or nil if unknown.
Either (:file PATH), or (:buffer BUF) for an entry with no file in the
project (an `@base' entry) whose `entry.get' source is shown read-only."
  (condition-case nil
      (if (helia-daemon-reachable-p root)
          (let ((e (helia--rpc root "entry.get" (list (cons "id" id)))))
            (cond
             ((plist-get e :path) (list :file (expand-file-name (plist-get e :path) root)))
             ((plist-get e :source) (list :buffer (helia--source-buffer root id (plist-get e :source))))))
        (list :file (helia--entry-path root id)))
    (error nil)))

(defun helia--source-buffer (root id text)
  "A read-only `helia-mode' buffer showing TEXT, the source of entry ID."
  (let ((buf (get-buffer-create (format "*helia source: %s*" id))))
    (with-current-buffer buf
      (unless (equal (buffer-string) text)
        (let ((inhibit-read-only t))
          (erase-buffer)
          (insert text)))
      (setq default-directory (file-name-as-directory root))
      ;; typst-ts-mode, the parent, signals without its grammar.
      (unless (derived-mode-p 'helia-mode) (ignore-errors (helia-mode)))
      (setq buffer-read-only t)
      (goto-char (point-min)))
    buf))

(defun helia--source-call (src fn)
  "Call FN with point at the start of a buffer holding SRC's text.
A file already visited is searched in its buffer (unsaved edits count)."
  (let ((buf (pcase src
               (`(:buffer ,b) b)
               (`(:file ,f) (find-buffer-visiting f)))))
    (if buf
        (with-current-buffer buf
          (save-excursion
            (save-restriction
              (widen)
              (goto-char (point-min))
              (funcall fn))))
      (with-temp-buffer
        (insert-file-contents (cadr src))
        (goto-char (point-min))
        (funcall fn)))))

(defun helia--source-location (src &optional regexp)
  "An xref location in SRC: the first match of REGEXP, or the start.
With REGEXP, return nil when it does not match.  The location is at
the start of group 1 when REGEXP has one."
  (helia--source-call
   src
   (lambda ()
     (when (or (null regexp) (re-search-forward regexp nil t))
       (when regexp (goto-char (or (match-beginning 1) (match-beginning 0))))
       (if (buffer-file-name)
           (xref-make-buffer-location (current-buffer) (point))
         (pcase src
           (`(:buffer ,b) (xref-make-buffer-location b (point)))
           (`(:file ,f) (xref-make-file-location f (line-number-at-pos) (current-column)))))))))

;;; Patterns

(defconst helia--ident-chars "[:alnum:]_-"
  "Characters of a typst identifier (after its first).")

(defun helia--let-regexp (name)
  "Regexp matching a top-level `#let' that binds NAME (group 1: NAME).
Plain `#let NAME' and destructuring `#let (a, NAME) = ..' both count."
  (concat "^[ \t]*#let[ \t]+\\(?:(\\(?:[^)\n]*[ ,]\\)?\\)?\\("
          (regexp-quote name) "\\)\\(?:[^" helia--ident-chars "]\\|$\\)"))

(defun helia--label-regexp (label)
  "Regexp matching the definition `<LABEL>'."
  (concat "<" (regexp-quote label) ">"))

(defun helia--imports ()
  "The `#import's and `#export's of the current buffer: a list of (ID . NAMES).
NAMES is `*', or an alist of (LOCAL . ORIGINAL) names (`a as b' binds b)."
  (save-excursion
    (goto-char (point-min))
    (let (out)
      (while (re-search-forward "^[ \t]*#import[ \t]+\"\\([^\"\n]+\\)\"[ \t]*:[ \t]*" nil t)
        (let* ((id (match-string-no-properties 1))
               (rest (if (eq (char-after) ?\()
                         (buffer-substring-no-properties
                          (1+ (point)) (or (ignore-errors (scan-lists (point) 1 0))
                                           (line-end-position)))
                       (buffer-substring-no-properties (point) (line-end-position))))
               (rest (replace-regexp-in-string "[()]\\|//.*" "" rest)))
          (push (cons id
                      (if (string-match-p "\\`[ \t\n]*\\*" rest)
                          '*
                        (delq nil
                              (mapcar (lambda (item)
                                        (pcase (split-string item "[ \t\n]+" t)
                                          (`(,orig "as" ,local) (cons local orig))
                                          (`(,name) (cons name name))))
                                      (split-string rest ",")))))
                out)))
      ;; #export("id", "a", "b"): the names bound as they are; none means all.
      (goto-char (point-min))
      (while (re-search-forward "^[ \t]*#export(\"\\([^\"\n]+\\)\"" nil t)
        (let* ((id (match-string-no-properties 1))
               (end (or (ignore-errors (scan-lists (match-beginning 0) 1 0)) (line-end-position)))
               names)
          (while (re-search-forward "\"\\([^\"\n]+\\)\"" end t)
            (push (cons (match-string-no-properties 1) (match-string-no-properties 1)) names))
          (push (cons id (if names (nreverse names) '*)) out)))
      (nreverse out))))

;;; What is at point

(defun helia--ref-at-point ()
  "What is at point, as a target for going to its definition, or nil.
One of (entry ID LABEL), (link STRING) for a `helia.link'/`transclude'
string (\"id\", \"id:label\" or \"<id:label>\"), (label LABEL) for a
label of this entry, or (ident NAME)."
  (or (helia--string-ref-at-point)
      (helia--at-ref-at-point)
      (helia--ident-at-point)))

(defun helia--at-ref-at-point ()
  "The `@id', `@id:label' or `@label' reference at point, or nil."
  (save-excursion
    (let ((pt (point)))
      (when (eq (char-after) ?@) (forward-char))
      (skip-chars-backward "[:alnum:]_./:-")
      (when (and (eq (char-before) ?@)
                 ;; Not an e-mail address.
                 (not (and (char-before (1- (point)))
                           (string-match-p "[[:alnum:]_]" (string (char-before (1- (point))))))))
        (when (and (looking-at "\\([[:alnum:]_./-]*\\)\\(?::\\([[:alnum:]_./-]+\\)\\)?")
                   (<= pt (match-end 0)))
          (let ((id (string-trim-right (match-string-no-properties 1) "[./]+"))
                (label (and (match-beginning 2)
                            (string-trim-right (match-string-no-properties 2) "[./]+"))))
            (cond
             ((and (string-empty-p id) label) (list 'label label))
             ((string-empty-p id) nil)
             ;; `@name' is a label of this entry before it is an entry.
             ((and (null label)
                   (save-excursion
                     (goto-char (point-min))
                     (re-search-forward (helia--label-regexp id) nil t)))
              (list 'label id))
             (t (list 'entry id label)))))))))

(defun helia--string-ref-at-point ()
  "The entry named by the string at point, when it names one, or nil."
  (let ((pt (point))
        (bol (line-beginning-position))
        found)
    (save-excursion
      (goto-char bol)
      (while (and (not found)
                  (re-search-forward "\"\\(\\(?:[^\"\\\n]\\|\\\\.\\)*\\)\"" (line-end-position) t))
        (when (and (>= pt (match-beginning 0)) (< pt (match-end 0)))
          (setq found (cons (match-string-no-properties 1) (match-beginning 0))))))
    (when found
      (let ((before (buffer-substring-no-properties bol (cdr found)))
            (s (car found)))
        (cond
         ((string-match-p "\\(?:^\\|[^[:alnum:]_]\\)#?import[ \t]*\\'" before)
          (list 'entry s nil))
         ((string-match-p "#export([ \t]*\\'" before)
          (list 'entry s nil))
         ((string-match-p "helia\\.\\(?:link\\|transclude\\)([ \t]*\\'" before)
          (list 'link s)))))))

(defun helia--ident-at-point ()
  "The identifier at point, as (ident NAME), or nil."
  (save-excursion
    (when (eq (char-after) ?#) (forward-char))
    (skip-chars-backward helia--ident-chars)
    (when (looking-at (concat "[[:alpha:]_][" helia--ident-chars "]*"))
      (let ((name (string-trim-right (match-string-no-properties 0) "-+")))
        (list 'ident name)))))

;;; Resolution

(defun helia--xref-entry (root id label)
  "The location of entry ID in project ROOT (at `<LABEL>' when found)."
  (let ((src (or (helia--entry-source root id)
                 (user-error "helia: no entry `%s'" id))))
    (or (and label (helia--source-location src (helia--label-regexp label)))
        (helia--source-location src))))

(defun helia--xref-link (root s)
  "The location of the target of `helia.link(S)' in project ROOT."
  (let ((s (string-remove-suffix ">" (string-remove-prefix "<" s))))
    (cond
     ((helia--entry-source root s) (helia--xref-entry root s nil))
     ((string-match "\\`\\([^:]*\\):\\(.+\\)\\'" s)
      (let ((id (match-string 1 s)) (label (match-string 2 s)))
        (if (string-empty-p id)
            (helia--source-location (list :buffer (current-buffer)) (helia--label-regexp label))
          (helia--xref-entry root id label))))
     (t (user-error "helia: no entry `%s'" s)))))

(defun helia--xref-ident (root src name &optional visited)
  "The location of the `#let' of NAME seen from SRC (a `helia--entry-source').
Looks in SRC itself, then in the entries SRC imports NAME from (explicitly,
then by `*'), transitively.  VISITED lists the entry IDs already searched."
  (or (helia--source-location src (helia--let-regexp name))
      (cl-loop for (id . orig)
               in (let ((imports (helia--source-call src #'helia--imports)))
                    (append
                     (cl-loop for (id . names) in imports
                              for hit = (and (listp names) (assoc name names))
                              when hit collect (cons id (cdr hit)))
                     (cl-loop for (id . names) in imports
                              when (eq names '*) collect (cons id name))))
               unless (member id visited)
               thereis (let ((s (helia--entry-source root id)))
                         (and s (helia--xref-ident root s orig (cons id visited)))))))

(defun helia--ref-definition (ref)
  "The xref location of REF (see `helia--ref-at-point'), or nil."
  (let ((root (helia-root-or-error)))
    (pcase ref
      (`(entry ,id ,label) (helia--xref-entry root id label))
      (`(link ,s) (helia--xref-link root s))
      (`(label ,label)
       (helia--source-location (list :buffer (current-buffer)) (helia--label-regexp label)))
      (`(ident ,name)
       (helia--xref-ident root (list :buffer (current-buffer)) name
                          (delq nil (list (helia--current-entry-id))))))))

;;; The xref backend

;;;###autoload
(defun helia-xref-backend ()
  "The helia xref backend, for `xref-backend-functions'."
  (and (derived-mode-p 'helia-mode) 'helia))

(cl-defmethod xref-backend-identifier-at-point ((_backend (eql helia)))
  (when-let* ((ref (helia--ref-at-point)))
    (propertize (pcase ref
                  (`(entry ,id ,label) (if label (concat id ":" label) id))
                  (`(,_ ,s) s))
                'helia-ref ref)))

(cl-defmethod xref-backend-definitions ((_backend (eql helia)) identifier)
  (let* ((ref (or (get-text-property 0 'helia-ref identifier)
                  ;; Typed at the prompt: an entry when one has that ID.
                  (if (helia--entry-source (helia-root-or-error) identifier)
                      (list 'entry identifier nil)
                    (list 'ident identifier))))
         (loc (helia--ref-definition ref)))
    (and loc (list (xref-make (substring-no-properties identifier) loc)))))

(cl-defmethod xref-backend-identifier-completion-table ((_backend (eql helia)))
  nil)

(defun helia-xref-setup ()
  "Use the helia xref backend in this buffer, before the global ones.
eglot, started later, puts its own backend in front of this one."
  (add-hook 'xref-backend-functions #'helia-xref-backend nil t))

(add-hook 'helia-mode-hook #'helia-xref-setup)

;;; Command

(defun helia--xref-find (backend)
  "Go to the definition of what is at point, as BACKEND sees it."
  (let ((id (or (xref-backend-identifier-at-point backend)
                (user-error "helia: nothing to go to at point")))
        (xref-backend-functions (list (lambda () backend))))
    (xref-find-definitions id)))

(defun helia-goto-definition ()
  "Go to the definition of the entry reference or name at point.
Uses the buffer's xref backend (eglot's `helia lsp' when eglot manages
the buffer), and falls back on the helia backend when it finds nothing."
  (interactive)
  (let ((backend (xref-find-backend)))
    ;; etags (the global default) would only prompt for a TAGS file.
    (if (memq backend '(nil helia etags))
        (helia--xref-find 'helia)
      (condition-case nil
          (helia--xref-find backend)
        (error (helia--xref-find 'helia))))))

(declare-function evil-define-key* "evil-core")
(declare-function evil-set-command-property "evil-common")

(with-eval-after-load 'evil
  (evil-set-command-property 'helia-goto-definition :jump t)
  (evil-define-key* '(normal motion) helia-mode-map "gd" #'helia-goto-definition))

(provide 'helia-xref)

;;; helia-xref.el ends here
