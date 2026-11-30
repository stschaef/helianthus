;;; helia-notes.el --- Note-taking workflow on top of helia -*- lexical-binding: t; -*-

;; The daily note-taking commands (in the spirit of org-roam, ported from a
;; Forester setup): find-or-create, insert link/transclusion, append, daily
;; note, capture, todo lists with in-place status cycling, tags, due dates,
;; priorities, sync, and a `helia serve' process.  They work from any buffer:
;; outside a helia project they use `helia-notes-default-root'.
;;
;; Everything goes through the daemon API (`entries.list', `query.run',
;; `entry.create', `entry.set') with the CLI as the fallback, so there is no
;; cache to invalidate: the daemon's view is always current.
;;
;; Suggested bindings (the leader keys of the author's config):
;;
;;   SPC r f  helia-notes-find          SPC r i  helia-notes-insert
;;   SPC r l  helia-notes-append        SPC r j  helia-notes-daily
;;   SPC r T  helia-notes-todo-here     SPC r c  helia-notes-capture
;;   SPC r a  helia-notes-agenda        SPC r q  helia-notes-query-* ...

;;; Code:

(require 'cl-lib)
(require 'seq)
(require 'subr-x)
(require 'tabulated-list)
(require 'helia)

(defgroup helia-notes nil
  "Note-taking workflow for helia projects."
  :group 'helia)

(defcustom helia-notes-default-root (expand-file-name "~/helianthus/notes/")
  "Project used by `helia-notes' commands outside any helia project."
  :type 'directory
  :group 'helia-notes)

(defcustom helia-notes-default-kind "note"
  "Kind of entries created from `helia-notes-find' and `helia-notes-new'."
  :type 'string
  :group 'helia-notes)

(defcustom helia-notes-recent-max 50
  "How many recently visited entries `helia-notes-find' lists first."
  :type 'integer
  :group 'helia-notes)

(defcustom helia-notes-ungrouped-tags '("private" "draft" "todo" "done" "icebox")
  "Tags that do not form a group in grouped todo lists (nor do `status-*')."
  :type '(repeat string)
  :group 'helia-notes)

(defcustom helia-notes-unlisted-tags '("agent-authored" "unlisted")
  "Entries with any of these tags are hidden from pickers and lists.
Mirror the project's `[project] unlisted-tags'; `helia-notes-toggle-unlisted'
shows them for the session."
  :type '(repeat string)
  :group 'helia-notes)

(defvar helia-notes-show-unlisted nil
  "Non-nil: pickers and lists include unlisted entries.")

(defvar helia-notes-recent nil
  "IDs of recently visited entries, most recent first.")

(with-eval-after-load 'savehist
  (defvar savehist-additional-variables)
  (add-to-list 'savehist-additional-variables 'helia-notes-recent))

;;; Project and entries

(defun helia-notes--root ()
  "The current buffer's helia project, else `helia-notes-default-root'."
  (or (helia-root)
      (and helia-notes-default-root (helia-root helia-notes-default-root))
      (user-error "helia: not in a helia project, and `helia-notes-default-root' is not one")))

(defun helia-notes--unlisted-p (entry)
  "Non-nil when ENTRY carries one of `helia-notes-unlisted-tags'."
  (seq-intersection (helia-notes--tags entry) helia-notes-unlisted-tags))

(defun helia-notes--entries (root)
  "The entries of ROOT (plists from `entries.list'), without the unlisted
ones unless `helia-notes-show-unlisted'."
  (let ((all (helia--entries-list root)))
    (if helia-notes-show-unlisted all (seq-remove #'helia-notes--unlisted-p all))))

;;;###autoload
(defun helia-notes-toggle-unlisted ()
  "Show or hide unlisted (e.g. agent-authored) entries in pickers and lists."
  (interactive)
  (setq helia-notes-show-unlisted (not helia-notes-show-unlisted))
  (when (derived-mode-p 'helia-notes-list-mode) (helia-notes-list-refresh))
  (message "helia: unlisted entries %s" (if helia-notes-show-unlisted "shown" "hidden")))

(defun helia-notes--tags (entry)
  "ENTRY's tags as a list of strings."
  (let ((tags (plist-get entry :tags)))
    (if (vectorp tags) (append tags nil) tags)))

(defun helia-notes--record (id)
  "Move ID to the front of `helia-notes-recent'."
  (when id
    (setq helia-notes-recent
          (seq-take (cons id (delete id helia-notes-recent)) helia-notes-recent-max))))

(defun helia-notes--record-buffer ()
  "Record the entry visited by the current buffer as recent."
  (helia-notes--record (helia--current-entry-id)))

(add-hook 'helia-mode-hook #'helia-notes--record-buffer)

(defun helia-notes--sorted (entries)
  "ENTRIES with the recently visited first, then the rest by mtime."
  (let ((rank (make-hash-table :test #'equal)))
    (cl-loop for id in helia-notes-recent for i from 0 do (puthash id i rank))
    (sort (copy-sequence entries)
          (lambda (a b)
            (let ((ra (gethash (plist-get a :id) rank))
                  (rb (gethash (plist-get b :id) rank)))
              (cond ((and ra rb) (< ra rb))
                    (ra t)
                    (rb nil)
                    (t (> (or (plist-get a :mtime) 0) (or (plist-get b :mtime) 0)))))))))

(defun helia-notes--candidate (entry)
  "The completion string of ENTRY: title, ID, kind and tags.
All four are part of the string, so any of them matches."
  (let ((tags (helia-notes--tags entry)))
    (concat (or (plist-get entry :title) (plist-get entry :id))
            "  " (propertize (plist-get entry :id) 'face 'font-lock-constant-face)
            "  " (propertize (or (plist-get entry :kind) "") 'face 'font-lock-type-face)
            (if tags
                (concat "  " (propertize (mapconcat (lambda (tg) (concat ":" tg)) tags "")
                                         'face 'font-lock-comment-face))
              ""))))

(defun helia-notes--read-entry (root prompt &optional require-match entries)
  "Read an entry of ROOT with PROMPT; return its plist.
Without REQUIRE-MATCH, input matching no entry is returned as a
string (a title for a new entry).  ENTRIES defaults to all of them."
  (let* ((alist (mapcar (lambda (e) (cons (helia-notes--candidate e) e))
                        (helia-notes--sorted (or entries (helia-notes--entries root)))))
         (table (lambda (string pred action)
                  (if (eq action 'metadata)
                      '(metadata (category . helia-entry) (display-sort-function . identity))
                    (complete-with-action action alist string pred))))
         (choice (completing-read prompt table nil require-match)))
    (or (cdr (assoc choice alist))
        (if require-match (user-error "No such entry") choice))))

(defun helia-notes--visit (root entry)
  "Visit ENTRY (a plist or an ID) of ROOT."
  (let ((id (if (stringp entry) entry (plist-get entry :id))))
    (helia-notes--record id)
    (find-file (helia--entry-path root id (and (consp entry) entry)))))

(defun helia-notes--create (root kind title &optional fields)
  "Create an entry of KIND titled TITLE in ROOT, with extra FIELDS.
Return `entry.create''s result (a plist with :path, :id, :cursor)."
  (helia--entry-create root kind nil (cons (cons "title" title) fields)))

(defun helia-notes--create-and-visit (root kind title)
  "Create an entry of KIND titled TITLE in ROOT and visit it at its cursor."
  (let ((result (helia-notes--create root kind title)))
    (find-file (or (plist-get result :path) (error "helia: entry.create returned no path")))
    (helia--goto-cursor result)
    (helia-notes--record-buffer)))

(defun helia-notes--read-kind (root &optional default)
  "Read a kind of ROOT, defaulting to DEFAULT or `helia-notes-default-kind'."
  (let ((kinds (condition-case nil (mapcar #'helia--kind-name (helia--kinds-list root)) (error nil)))
        (default (or default helia-notes-default-kind)))
    (if kinds
        (completing-read (format-prompt "Kind" default) kinds nil t nil nil default)
      (read-string (format-prompt "Kind" default) nil nil default))))

;;; Find, insert, append

;;;###autoload
(defun helia-notes-find ()
  "Visit an entry, or create one titled by the input when nothing matches.
Candidates show title, ID, kind and tags, recently visited first."
  (interactive)
  (let* ((root (helia-notes--root))
         (choice (helia-notes--read-entry root "Entry: ")))
    (if (stringp choice)
        (unless (string-empty-p (string-trim choice))
          (helia-notes--create-and-visit root (helia-notes--read-kind root) (string-trim choice)))
      (helia-notes--visit root choice))))

;;;###autoload
(defun helia-notes-new (title &optional kind)
  "Create an entry titled TITLE (of KIND, prompted) and visit it."
  (interactive (list (read-string "Title: ")))
  (let ((root (helia-notes--root)))
    (helia-notes--create-and-visit root (or kind (helia-notes--read-kind root)) title)))

;;;###autoload
(defun helia-notes-insert (&optional transclude)
  "Insert a link to an entry, or with a prefix arg TRANSCLUDE, a transclusion.
Interactively, asks which after choosing the entry."
  (interactive (list current-prefix-arg))
  (let* ((root (helia-notes--root))
         (entry (helia-notes--read-entry root "Insert: " t))
         (id (plist-get entry :id))
         (how (if transclude "transclude"
                (completing-read "Insert as: " '("link" "transclude") nil t nil nil "link"))))
    (if (equal how "transclude")
        (insert (format "#helia.transclude(%S)" id))
      (insert "@" id))))

;;;###autoload
(defun helia-notes-append ()
  "Visit an entry at its end, on a fresh paragraph, ready to type."
  (interactive)
  (let ((root (helia-notes--root)))
    (helia-notes--visit root (helia-notes--read-entry root "Append to: " t))
    (goto-char (point-max))
    (skip-chars-backward " \t\n")
    (delete-region (point) (point-max))
    (insert "\n\n")
    (when (fboundp 'evil-insert-state) (evil-insert-state))))

;;; Daily notes and capture

(defun helia-notes--today () (format-time-string "%F"))

;;;###autoload
(defun helia-notes-daily ()
  "Visit today's daily entry, creating it when there is none."
  (interactive)
  (let* ((root (helia-notes--root))
         (today (helia-notes--today))
         (rows (helia--query-run
                root (format "?X -: kind ?X \"daily\", date ?X ?D, ?D >= date-add %S 0, ?D < date-add %S 1"
                             today today)))
         (id (and rows (helia--row-entry-ref (car rows)))))
    (if id
        (helia-notes--visit root id)
      (helia-notes--create-and-visit root "daily" today))))

;;;###autoload
(defun helia-notes-todo-here (title)
  "Create a pending todo titled TITLE and transclude it at point.
The todo is not visited; the current buffer is saved."
  (interactive (list (read-string "Todo: ")))
  (let* ((root (helia-notes--root))
         (result (helia-notes--create root "todo" title))
         (id (or (plist-get result :id)
                 (file-name-base (or (plist-get result :path) (error "helia: entry.create returned no path"))))))
    (unless (bolp) (insert "\n"))
    (insert (format "#helia.transclude(%S)\n" id))
    (when buffer-file-name (save-buffer))
    (message "helia: todo %s" id)))

(defvar helia-notes-capture-kinds
  '(("todo" . "todo") ("note" . "note") ("definition" . "definition")
    ("daily" . daily) ("reference" . reference))
  "Choices of `helia-notes-capture': (LABEL . KIND), or a symbol for a
special action (`daily': today's daily; `reference': `helia ref add').")

;;;###autoload
(defun helia-notes-capture (what)
  "Capture WHAT: a titled todo, note or definition, the daily, or a reference."
  (interactive (list (completing-read "Capture: " (mapcar #'car helia-notes-capture-kinds) nil t)))
  (pcase (cdr (assoc what helia-notes-capture-kinds))
    ('daily (helia-notes-daily))
    ('reference (call-interactively #'helia-notes-add-reference))
    (kind (helia-notes--create-and-visit (helia-notes--root) kind (read-string "Title: ")))))

;;;###autoload
(defun helia-notes-add-reference (input)
  "Add a reference from INPUT (arXiv ID, DOI, dblp:KEY, URL): `helia ref add'."
  (interactive (list (read-string "arXiv ID, DOI, dblp:KEY or URL: ")))
  (let ((root (helia-notes--root)))
    (message "helia: fetching %s..." input)
    (message "%s" (string-trim (helia--cli root "ref" "add" input)))))

;;; Metadata of the current entry

(defun helia-notes--current (root)
  "The current buffer's entry ID in ROOT, else one read with completion."
  (or (helia--current-entry-id)
      (and (derived-mode-p 'helia-notes-list-mode) (tabulated-list-get-id))
      (plist-get (helia-notes--read-entry root "Entry: " t) :id)))

(defun helia-notes--set (root id field value &optional expr)
  "Set FIELD of entry ID to VALUE (a typst expression when EXPR), then revert."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root "entry.set" `(("id" . ,id) ("field" . ,field) ("value" . ,value)
                                     ,@(and expr '(("expr" . t)))))
    (apply #'helia--cli root "set" (append (and expr '("--expr")) (list id field value))))
  (helia-notes--revert-entry id))

(defun helia-notes--revert-entry (id)
  "Revert unmodified buffers visiting entry ID."
  (dolist (buf (buffer-list))
    (with-current-buffer buf
      (when (and buffer-file-name (not (buffer-modified-p))
                 (equal (file-name-base buffer-file-name) id))
        (revert-buffer t t t)))))

(defun helia-notes--all-tags (root &optional entries)
  "Every tag used in ROOT (or among ENTRIES, when given), sorted."
  (sort (delete-dups (mapcan (lambda (e) (copy-sequence (helia-notes--tags e)))
                             (or entries (helia-notes--entries root))))
        #'string<))

;;;###autoload
(defun helia-notes-add-tag (tag &optional entries)
  "Add TAG to the current entry (completing over the project's tags).
ENTRIES is the project's entry list when already fetched (interactively,
it is fetched once for both the completion and the entry's current tags)."
  (interactive (let ((entries (helia-notes--entries (helia-notes--root))))
                 (list (completing-read "Tag: " (helia-notes--all-tags nil entries)) entries)))
  (let* ((root (helia-notes--root))
         (id (helia-notes--current root))
         (entry (seq-find (lambda (e) (equal (plist-get e :id) id)) (or entries (helia-notes--entries root))))
         (tags (helia-notes--tags entry)))
    (if (member tag tags)
        (message "helia: %s already has tag %s" id tag)
      (helia-notes--set root id "tags"
                        (format "(%s,)" (mapconcat (lambda (tg) (format "%S" tg)) (append tags (list tag)) ", "))
                        t)
      (message "helia: tagged %s %s" id tag))))

;;;###autoload
(defun helia-notes-set-due (date)
  "Set the current entry's due DATE (YYYY-MM-DD)."
  (interactive (list (if (fboundp 'org-read-date) (org-read-date) (read-string "Due (YYYY-MM-DD): "))))
  (let ((root (helia-notes--root)))
    (helia-notes--set root (helia-notes--current root) "due" date)))

;;;###autoload
(defun helia-notes-set-priority (priority)
  "Set the current entry's PRIORITY."
  (interactive (list (completing-read "Priority: " '("high" "medium" "low") nil t)))
  (let ((root (helia-notes--root)))
    (helia-notes--set root (helia-notes--current root) "priority" priority)))

;;;###autoload
(defun helia-notes-cycle-status ()
  "Cycle the todo status of the current entry (or list row)."
  (interactive)
  (let* ((root (helia-notes--root))
         (id (helia-notes--current root))
         (next (helia--next-status (helia--entry-status root id))))
    (helia-notes--set root id "status" next)
    (when (derived-mode-p 'helia-notes-list-mode)
      (helia-notes-list-refresh))
    (message "helia: %s -> %s" id next)))

;;; Todo and entry lists

(defface helia-notes-pending '((t :inherit warning :weight normal))
  "Face for pending todos." :group 'helia-notes)
(defface helia-notes-in-progress '((t :inherit font-lock-function-name-face))
  "Face for todos in progress." :group 'helia-notes)
(defface helia-notes-closed '((t :inherit shadow))
  "Face for done and cancelled todos." :group 'helia-notes)

(defvar-local helia-notes--list-root nil
  "Project root of a list buffer.")

(defvar-local helia-notes--list-spec nil
  "What a list buffer shows: (TITLE FILTER GROUPED), FILTER a predicate on rows.")

(defun helia-notes--rows (root)
  "Rows for list buffers: every entry, with its todo status, due date and priority."
  (let ((todo (make-hash-table :test #'equal))
        (prio (make-hash-table :test #'equal)))
    (dolist (r (helia--query-run root "?X, ?S, ?D -: todo ?X ?S ?D"))
      (puthash (helia--row-entry-ref r) (cons (plist-get r :S) (plist-get r :D)) todo))
    (dolist (r (helia--query-run root "?X, ?P -: meta ?X \"priority\" ?P"))
      (puthash (helia--row-entry-ref r) (plist-get r :P) prio))
    (mapcar (lambda (e)
              (let ((td (gethash (plist-get e :id) todo)))
                (append (list :status (car td)
                              :due (let ((d (cdr td))) (and (stringp d) (not (string-empty-p d)) (substring d 0 (min 10 (length d)))))
                              :priority (gethash (plist-get e :id) prio))
                        e)))
            (helia-notes--entries root))))

(defun helia-notes--active-p (row)
  "Non-nil when ROW is an open todo."
  (member (plist-get row :status) '("pending" "in-progress")))

(defun helia-notes--status-face (status)
  "The face of todo STATUS."
  (pcase status
    ("pending" 'helia-notes-pending)
    ("in-progress" 'helia-notes-in-progress)
    ((or "done" "cancelled") 'helia-notes-closed)
    (_ 'default)))

(defun helia-notes--group-of (row)
  "The group tags of ROW, for grouped lists (at least \"Other\")."
  (or (seq-remove (lambda (tg) (or (member tg helia-notes-ungrouped-tags) (string-prefix-p "status-" tg)))
                  (helia-notes--tags row))
      '("Other")))

(defun helia-notes--list-entry (row &optional group)
  "A `tabulated-list-entries' element for ROW, under GROUP when grouped."
  (let* ((status (or (plist-get row :status) ""))
         (face (helia-notes--status-face status)))
    (list (plist-get row :id)
          (vconcat
           (and group (list (propertize group 'face 'font-lock-keyword-face)))
           (list (or (plist-get row :due) "")
                 (propertize status 'face face)
                 (or (plist-get row :priority) "")
                 (or (plist-get row :kind) "")
                 (propertize (or (plist-get row :title) (plist-get row :id))
                             'face (if (member status '("done" "cancelled")) 'helia-notes-closed 'default))
                 (propertize (plist-get row :id) 'face 'font-lock-comment-face))))))

(defun helia-notes--due< (a b)
  "Order list entries A and B by due date, undated last."
  (let ((da (aref (cadr a) (if (= (length (cadr a)) 7) 1 0)))
        (db (aref (cadr b) (if (= (length (cadr b)) 7) 1 0))))
    (cond ((string-empty-p da) nil)
          ((string-empty-p db) t)
          (t (string< da db)))))

(defun helia-notes--group< (a b)
  "Order grouped list entries A and B by group, case-insensitively, \"Other\" last."
  (let ((ga (aref (cadr a) 0)) (gb (aref (cadr b) 0)))
    (cond ((equal ga gb) (helia-notes--due< a b))
          ((equal ga "Other") nil)
          ((equal gb "Other") t)
          (t (string-lessp (downcase ga) (downcase gb))))))

(defun helia-notes-list-refresh ()
  "Recompute the list buffer from the project."
  (interactive)
  (pcase-let* ((`(,_title ,filter ,grouped) helia-notes--list-spec)
               (rows (seq-filter filter (helia-notes--rows helia-notes--list-root)))
               (pos (point)))
    (setq tabulated-list-format
          (vconcat (and grouped '(("Group" 16 helia-notes--group<)))
                   '(("Due" 11 helia-notes--due<) ("Status" 12 t) ("Prio" 7 t) ("Kind" 11 t)
                     ("Title" 60 t) ("ID" 14 t))))
    (setq tabulated-list-entries
          (if grouped
              (mapcan (lambda (r) (mapcar (lambda (g) (helia-notes--list-entry r g)) (helia-notes--group-of r)))
                      rows)
            (mapcar #'helia-notes--list-entry rows)))
    (setq tabulated-list-sort-key (cons (if grouped "Group" "Due") nil))
    (tabulated-list-init-header)
    (tabulated-list-print t)
    (goto-char (min pos (point-max)))))

(defun helia-notes--show-list (title filter &optional grouped)
  "Show the entries passing FILTER in a list buffer named after TITLE."
  (let ((root (or helia-notes--list-root (helia-notes--root)))
        (buf (get-buffer-create (format "*helia: %s*" title))))
    (with-current-buffer buf
      (helia-notes-list-mode)
      (setq helia-notes--list-root root)
      (setq default-directory root)
      (setq helia-notes--list-spec (list title filter grouped))
      (setq header-line-format
            (list " " (propertize title 'face 'bold)
                  (propertize "   RET follow  C-RET source  o other window  p preview  t cycle  ft/fs narrow  gt group  gu unlisted  gr refresh"
                              'face 'shadow)))
      (helia-notes-list-refresh))
    (pop-to-buffer-same-window buf)))

(defun helia-notes-list-open (&optional other-window)
  "Visit the entry on this row (in another window with OTHER-WINDOW)."
  (interactive)
  (let ((id (or (tabulated-list-get-id) (user-error "No entry on this line")))
        (root helia-notes--list-root))
    (helia-notes--record id)
    (funcall (if other-window #'find-file-other-window #'find-file) (helia--entry-path root id))))

(defun helia-notes--cell-at-point ()
  "(COLUMN . VALUE) of the list cell at point, or nil."
  (when-let* ((col (get-text-property (point) 'tabulated-list-column-name))
              (entry (tabulated-list-get-entry))
              (i (cl-position col (append tabulated-list-format nil) :key #'car :test #'equal)))
    (cons col (string-trim (substring-no-properties (aref entry i))))))

(defun helia-notes-list-dwim ()
  "Follow what is at point, like RET in a preview.
On a group (tag), status, kind, priority or due date: list the entries
sharing it.  Elsewhere: preview the row's entry, browsable in turn."
  (interactive)
  (let ((id (or (tabulated-list-get-id) (user-error "No entry on this line")))
        (root helia-notes--list-root))
    (pcase (helia-notes--cell-at-point)
      ((and `("Group" . ,tag) (guard (not (member tag '("" "Other")))))
       (helia-notes--show-list (format "Tag: %s" tag) (lambda (r) (member tag (helia-notes--tags r)))))
      ((and `("Status" . ,v) (guard (not (string-empty-p v))))
       (helia-notes--show-list (format "Status: %s" v) (lambda (r) (equal (plist-get r :status) v))))
      ((and `("Kind" . ,v) (guard (not (string-empty-p v))))
       (helia-notes--show-list (format "Kind: %s" v) (lambda (r) (equal (plist-get r :kind) v))))
      ((and `("Prio" . ,v) (guard (not (string-empty-p v))))
       (helia-notes--show-list (format "Priority: %s" v) (lambda (r) (equal (plist-get r :priority) v))))
      ((and `("Due" . ,v) (guard (not (string-empty-p v))))
       (helia-notes--show-list (format "Due: %s" v) (lambda (r) (equal (plist-get r :due) v))))
      (_ (helia-notes--record id)
         (helia-view-entry root id)))))

(defun helia-notes-list-open-other-window ()
  "Visit the entry on this row in another window."
  (interactive)
  (helia-notes-list-open t))

(defun helia-notes-list-preview ()
  "Preview the entry on this row in a side window."
  (interactive)
  (let ((id (or (tabulated-list-get-id) (user-error "No entry on this line")))
        (root helia-notes--list-root))
    (save-selected-window
      (select-window (display-buffer (get-buffer-create "*helia: preview*")
                                     '(display-buffer-in-side-window (side . right) (window-width . 0.45))))
      (unless (derived-mode-p 'helia-view-mode) (helia-view-mode))
      (helia-view-entry root id))))

(defun helia-notes-list-narrow-tag (tag)
  "Keep only the rows tagged TAG."
  (interactive (list (completing-read "Tag: " (helia-notes--all-tags helia-notes--list-root))))
  (pcase-let ((`(,title ,filter ,grouped) helia-notes--list-spec))
    (setq helia-notes--list-spec
          (list (format "%s [%s]" title tag)
                (lambda (r) (and (funcall filter r) (member tag (helia-notes--tags r))))
                grouped))
    (rename-buffer (format "*helia: %s*" (car helia-notes--list-spec)) t)
    (helia-notes-list-refresh)))

(defun helia-notes-list-narrow-status (status)
  "Keep only the rows whose todo status is STATUS."
  (interactive (list (completing-read "Status: " helia-todo-statuses nil t)))
  (pcase-let ((`(,title ,filter ,grouped) helia-notes--list-spec))
    (setq helia-notes--list-spec
          (list (format "%s [%s]" title status)
                (lambda (r) (and (funcall filter r) (equal status (plist-get r :status))))
                grouped))
    (rename-buffer (format "*helia: %s*" (car helia-notes--list-spec)) t)
    (helia-notes-list-refresh)))

(defun helia-notes-list-toggle-grouping ()
  "Toggle grouping the rows by tag."
  (interactive)
  (setf (nth 2 helia-notes--list-spec) (not (nth 2 helia-notes--list-spec)))
  (helia-notes-list-refresh))

(defvar helia-notes-list-mode-map
  (let ((m (make-sparse-keymap)))
    (set-keymap-parent m tabulated-list-mode-map)
    (define-key m (kbd "RET") #'helia-notes-list-dwim)
    (define-key m (kbd "C-<return>") #'helia-notes-list-open)
    (define-key m (kbd "o") #'helia-notes-list-open-other-window)
    (define-key m (kbd "p") #'helia-notes-list-preview)
    (define-key m (kbd "t") #'helia-notes-cycle-status)
    (define-key m (kbd "g") #'helia-notes-list-refresh)
    m)
  "Keymap for `helia-notes-list-mode'.")

(define-derived-mode helia-notes-list-mode tabulated-list-mode "Helia-List"
  "Entries and todos of a helia project.

\\{helia-notes-list-mode-map}"
  (setq tabulated-list-padding 1))

(defvar evil-normal-state-modes)
(declare-function evil-define-key* "evil-core")

(with-eval-after-load 'evil
  (add-to-list 'evil-normal-state-modes 'helia-notes-list-mode)
  (evil-define-key* 'normal helia-notes-list-mode-map
    (kbd "RET") #'helia-notes-list-dwim
    (kbd "C-<return>") #'helia-notes-list-open
    "o" #'helia-notes-list-open-other-window
    "p" #'helia-notes-list-preview
    "t" #'helia-notes-cycle-status
    "gr" #'helia-notes-list-refresh
    "gt" #'helia-notes-list-toggle-grouping
    "gu" #'helia-notes-toggle-unlisted
    "ft" #'helia-notes-list-narrow-tag
    "fs" #'helia-notes-list-narrow-status
    "s" #'tabulated-list-sort
    "q" #'quit-window))

;;;###autoload
(defun helia-notes-agenda ()
  "Open todos, soonest due first."
  (interactive)
  (helia-notes--show-list "Agenda" #'helia-notes--active-p))

;;;###autoload
(defun helia-notes-query-todos ()
  "Open todos grouped by tag (`gt' toggles grouping)."
  (interactive)
  (helia-notes--show-list "Todos" #'helia-notes--active-p t))

;;;###autoload
(defun helia-notes-query-pending ()
  "Pending todos."
  (interactive)
  (helia-notes--show-list "Pending" (lambda (r) (equal (plist-get r :status) "pending"))))

;;;###autoload
(defun helia-notes-query-in-progress ()
  "Todos in progress."
  (interactive)
  (helia-notes--show-list "In progress" (lambda (r) (equal (plist-get r :status) "in-progress"))))

;;;###autoload
(defun helia-notes-query-all-todos ()
  "Every todo, whatever its status."
  (interactive)
  (helia-notes--show-list "All todos" (lambda (r) (plist-get r :status))))

;;;###autoload
(defun helia-notes-query-definitions ()
  "Entries of the `definition' kind."
  (interactive)
  (helia-notes--show-list "Definitions" (lambda (r) (equal (plist-get r :kind) "definition"))))

;;;###autoload
(defun helia-notes-query-by-tag (tag)
  "Entries tagged TAG."
  (interactive (list (completing-read "Tag: " (helia-notes--all-tags (helia-notes--root)))))
  (helia-notes--show-list (format "Tag: %s" tag) (lambda (r) (member tag (helia-notes--tags r)))))

;;;###autoload
(defun helia-notes-query-by-kind (kind)
  "Entries of KIND."
  (interactive (list (helia-notes--read-kind (helia-notes--root))))
  (helia-notes--show-list (format "Kind: %s" kind) (lambda (r) (equal (plist-get r :kind) kind))))

;;; Preview in a browser, sync, serve, build

;;;###autoload
(defun helia-notes-preview-browser ()
  "Open the current entry's page from `helia serve' in a browser."
  (interactive)
  (browse-url (helia--preview-url (helia-notes--current (helia-notes--root)))))

;;;###autoload
(defun helia-notes-sync ()
  "Run the project's `sync.sh' (pull, commit, push), asynchronously."
  (interactive)
  (let* ((root (helia-notes--root))
         (script (expand-file-name "sync.sh" root)))
    (unless (file-executable-p script)
      (user-error "helia: no executable sync.sh in %s" root))
    (let ((default-directory root))
      (set-process-sentinel
       (start-process "helia-sync" "*helia-sync*" script)
       (lambda (p _)
         (when (memq (process-status p) '(exit signal))
           (message "helia: sync %s" (if (zerop (process-exit-status p)) "done" "failed (see *helia-sync*)"))))))
    (message "helia: syncing...")))

(defun helia-notes--serve-process ()
  "The running `helia serve' process started from Emacs, if any."
  (get-process "helia-serve"))

;;;###autoload
(defun helia-notes-serve-start ()
  "Start `helia serve' for the project (build, watch, live reload)."
  (interactive)
  (if (process-live-p (helia-notes--serve-process))
      (message "helia: already serving")
    (let ((default-directory (helia-notes--root)))
      (start-process "helia-serve" "*helia serve*" helia-executable "serve"
                     "--port" (number-to-string helia-serve-port))
      (message "helia: serving http://localhost:%d/" helia-serve-port))))

;;;###autoload
(defun helia-notes-serve-stop ()
  "Stop the `helia serve' started from Emacs."
  (interactive)
  (if-let* ((p (helia-notes--serve-process)))
      (progn (interrupt-process p) (message "helia: stopped serving"))
    (message "helia: not serving")))

;;;###autoload
(defun helia-notes-serve-restart ()
  "Restart `helia serve'."
  (interactive)
  (when-let* ((p (helia-notes--serve-process)))
    (interrupt-process p)
    (while (process-live-p p) (accept-process-output p 0.1)))
  (helia-notes-serve-start))

;;;###autoload
(defun helia-notes-serve-status ()
  "Say whether `helia serve' is running."
  (interactive)
  (message "helia: %s" (if (process-live-p (helia-notes--serve-process))
                           (format "serving http://localhost:%d/" helia-serve-port)
                         "not serving from Emacs")))

;;;###autoload
(defun helia-notes-build ()
  "Build the project once, with output in *helia build*."
  (interactive)
  (let ((default-directory (helia-notes--root)))
    (compile (format "%s build" (shell-quote-argument helia-executable)))))

(provide 'helia-notes)

;;; helia-notes.el ends here
