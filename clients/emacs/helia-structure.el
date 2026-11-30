;;; helia-structure.el --- Structure edits: extract, inline, refile, archive -*- lexical-binding: t; -*-

;; Syntax-tree based structure edits of helia entries (helia-build `structure';
;; daemon methods `entry.extract', `entry.inline', `entry.refile',
;; `todos.archive'; the `helia extract/inline/refile/archive' commands when
;; no daemon runs):
;;
;; - `helia-extract-section': cut the section at point into a new entry and
;;   leave `#helia.transclude("<new>")'.
;; - `helia-inline-transclusion': replace the transclusion on the current line
;;   with the child's body (with a prefix argument, delete the child when
;;   nothing else references it).
;; - `helia-refile-section': move the section at point into another entry (at
;;   its end, or under one of its headings).
;; - `helia-archive-done': move done/cancelled todos into the archive
;;   directory and/or tag them `archived'.
;;
;; Each command first shows the dry-run diff in *helia structure* and asks
;; before applying (see `helia-structure-confirm'); the edit is applied
;; atomically and the visited buffers it touched are reverted.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'helia)

(defcustom helia-structure-confirm t
  "When non-nil, structure edits show their diff and ask before applying."
  :type 'boolean
  :group 'helia)

(defcustom helia-structure-rewrite-links nil
  "When non-nil, extract and refile also rewrite references from other entries."
  :type 'boolean
  :group 'helia)

(defconst helia-structure--buffer "*helia structure*"
  "Buffer showing structure-edit previews and reports.")

;;; Transport

(defun helia-structure--cli-args (method params)
  "The `helia' argument list doing METHOD with PARAMS (an alist) in-process."
  (let ((get (lambda (k) (cdr (assoc k params))))
        (flag (lambda (k f) (when (eq (cdr (assoc k params)) t) (list f))))
        (opt (lambda (k f) (let ((v (cdr (assoc k params))))
                             (when (and v (not (eq v :json-false)))
                               (list f (format "%s" v)))))))
    (append
     (pcase method
       ("entry.extract" (append (list "extract" (funcall get "id"))
                                (funcall opt "heading" "--heading")
                                (funcall opt "kind" "--kind")
                                (funcall opt "new_id" "--id")
                                (funcall flag "rewrite_external" "--rewrite-links")))
       ("entry.inline" (append (list "inline" (funcall get "id"))
                               (funcall opt "transclusion" "--transclusion")
                               (funcall flag "delete_child" "--delete-child")))
       ("entry.refile" (append (list "refile" (funcall get "id"))
                               (funcall opt "heading" "--heading")
                               (funcall opt "to" "--to")
                               (funcall opt "after" "--after")
                               (funcall flag "rewrite_external" "--rewrite-links")))
       ("todos.archive" (append (list "archive")
                                (funcall opt "older_than" "--older-than")
                                (funcall opt "mode" "--mode")
                                (funcall opt "dir" "--dir")))
       (_ (error "helia: unknown structure method %s" method)))
     (funcall flag "dry_run" "--dry-run")
     (list "--json"))))

(defun helia-structure--call (root method params)
  "Run METHOD with PARAMS (an alist) against ROOT: the daemon, else the CLI."
  (if (helia-daemon-reachable-p root)
      (condition-case err
          (helia--rpc root method params)
        (error (user-error "helia: %s" (replace-regexp-in-string
                                     "\\`helia-daemon: " "" (error-message-string err)))))
    (apply #'helia--cli-json root (helia-structure--cli-args method params))))

;;; Display

(defun helia-structure--summary (report)
  "A one-line summary of REPORT."
  (let* ((dry (eq (plist-get report :dry_run) t))
         (files (plist-get report :files))
         (todos (plist-get report :todos)))
    (concat (format "helia %s: %s %d file(s)" (plist-get report :op)
                    (if dry "would change" "changed") (length files))
            (if todos (format ", %d todo(s)" (length todos)) "")
            (if (plist-get report :new_id) (format ", new entry %s" (plist-get report :new_id)) "")
            (if (plist-get report :deleted) (format ", deleted %s" (plist-get report :deleted)) "")
            (if (plist-get report :broken)
                (format ", %d broken reference(s)" (length (plist-get report :broken)))
              ""))))

(defun helia-structure--show (report)
  "Show REPORT (a structure-edit report plist) in `helia-structure--buffer'."
  (with-current-buffer (get-buffer-create helia-structure--buffer)
    (let ((inhibit-read-only t))
      (erase-buffer)
      (insert (helia-structure--summary report) "\n")
      (dolist (w (plist-get report :warnings))
        (insert "warning: " w "\n"))
      (dolist (b (plist-get report :broken))
        (insert (format "breaks %s:%s: @%s (would be @%s)\n" (plist-get b :path) (plist-get b :line)
                        (plist-get b :target) (plist-get b :suggested))))
      (dolist (r (plist-get report :rewritten))
        (insert (format "rewrites %s:%s: @%s -> @%s\n" (plist-get r :path) (plist-get r :line)
                        (plist-get r :from) (plist-get r :to))))
      (dolist (td (plist-get report :todos))
        (insert (format "archive %s [%s] %s%s\n" (plist-get td :id) (plist-get td :status)
                        (plist-get td :title)
                        (if (plist-get td :date) (format " (%s)" (plist-get td :date)) ""))))
      (insert "\n" (or (plist-get report :diff) ""))
      (goto-char (point-min)))
    (if (fboundp 'diff-mode) (diff-mode) (special-mode))
    (setq buffer-read-only t)
    (current-buffer)))

;;; Buffers

(defun helia-structure--prepare ()
  "Save the current buffer if needed (edits are applied to files)."
  (when (and buffer-file-name (buffer-modified-p))
    (if (or (not helia-structure-confirm)
            (y-or-n-p (format "Save %s first? " (buffer-name))))
        (save-buffer)
      (user-error "helia: save the buffer first"))))

(defun helia-structure--refresh (report)
  "Revert or retarget the buffers visiting files REPORT changed."
  (dolist (f (plist-get report :files))
    (let* ((path (plist-get f :path))
           (buf (and path (find-buffer-visiting path))))
      (when buf
        (with-current-buffer buf
          (pcase (plist-get f :action)
            ("delete" (unless (buffer-modified-p) (kill-buffer buf)))
            ("move" (set-visited-file-name (plist-get f :to) t)
                    (unless (buffer-modified-p) (revert-buffer t t t)))
            (_ (unless (buffer-modified-p) (revert-buffer t t t)))))))))

(defun helia-structure--run (root method params)
  "Preview (unless `helia-structure-confirm' is nil) and apply METHOD/PARAMS.
Return the applied report, or nil when the user declined."
  (let ((go t))
    (when helia-structure-confirm
      (let ((preview (helia-structure--call root method (append params '(("dry_run" . t))))))
        (display-buffer (helia-structure--show preview))
        (setq go (and (or (plist-get preview :files) (plist-get preview :todos))
                      (y-or-n-p (concat (helia-structure--summary preview) ". Apply? "))))))
    (when go
      (let ((report (helia-structure--call root method (append params '(("dry_run" . :json-false))))))
        (helia-structure--refresh report)
        (helia-structure--show report)
        (message "%s" (helia-structure--summary report))
        report))))

(defun helia-structure--entry-id ()
  "The entry of the current buffer, or an error."
  (or (helia--current-entry-id) (user-error "helia: not visiting an entry")))

(defun helia-structure--heading-at-point ()
  "The heading selector for the section containing point (`byte:N')."
  (format "byte:%d" (1- (position-bytes (point)))))

;;; Commands

;;;###autoload
(defun helia-extract-section (&optional kind new-id)
  "Cut the section at point into a new entry, leaving a transclusion.
With a prefix argument, prompt for the new entry's KIND and NEW-ID."
  (interactive
   (when current-prefix-arg
     (list (let ((k (read-string "Kind (default note): "))) (unless (string-empty-p k) k))
           (let ((i (read-string "New ID (default: allocated): "))) (unless (string-empty-p i) i)))))
  (let ((root (helia-root-or-error))
        (id (helia-structure--entry-id)))
    (helia-structure--prepare)
    (let ((report (helia-structure--run
                   root "entry.extract"
                   (append `(("id" . ,id) ("heading" . ,(helia-structure--heading-at-point)))
                           (when kind `(("kind" . ,kind)))
                           (when new-id `(("new_id" . ,new-id)))
                           (when helia-structure-rewrite-links '(("rewrite_external" . t)))))))
      (plist-get report :new_id))))

;;;###autoload
(defun helia-inline-transclusion (&optional delete-child)
  "Replace the transclusion on the current line with the child's body.
With a prefix argument, DELETE-CHILD when nothing else references it."
  (interactive "P")
  (let ((root (helia-root-or-error))
        (id (helia-structure--entry-id)))
    (helia-structure--prepare)
    (helia-structure--run root "entry.inline"
                       (append `(("id" . ,id)
                                 ("transclusion" . ,(number-to-string (line-number-at-pos))))
                               (when delete-child '(("delete_child" . t)))))))

;;;###autoload
(defun helia-refile-section (to &optional after)
  "Move the section at point into entry TO (under heading AFTER, or at its end)."
  (interactive
   (let* ((root (helia-root-or-error))
          (to (helia--completing-read-entry-id root "Refile to: "))
          (after (read-string (format "Under which heading of %s (label, line; empty: at the end): " to))))
     (list to (unless (string-empty-p after) after))))
  (let ((root (helia-root-or-error))
        (id (helia-structure--entry-id)))
    (helia-structure--prepare)
    (helia-structure--run root "entry.refile"
                       (append `(("id" . ,id) ("heading" . ,(helia-structure--heading-at-point)) ("to" . ,to))
                               (when after `(("after" . ,after)))
                               (when helia-structure-rewrite-links '(("rewrite_external" . t)))))))

;;;###autoload
(defun helia-archive-done (&optional older-than mode)
  "Archive done and cancelled todos OLDER-THAN (e.g. \"30d\"; empty: all).
MODE is \"move\" (default), \"tag\" or \"both\"; a prefix argument prompts."
  (interactive
   (list (let ((s (read-string "Archive todos done at least (e.g. 30d; empty: all): ")))
           (unless (string-empty-p s) s))
         (when current-prefix-arg
           (completing-read "Mode: " '("move" "tag" "both") nil t nil nil "move"))))
  (let ((root (helia-root-or-error)))
    (helia-structure--run root "todos.archive"
                       (append (when older-than `(("older_than" . ,older-than)))
                               (when mode `(("mode" . ,mode)))))))

(define-key helia-mode-map (kbd "C-c C-w") #'helia-refile-section)
(define-key helia-mode-map (kbd "C-c C-x x") #'helia-extract-section)
(define-key helia-mode-map (kbd "C-c C-x i") #'helia-inline-transclusion)
(define-key helia-mode-map (kbd "C-c C-x A") #'helia-archive-done)

(provide 'helia-structure)
;;; helia-structure.el ends here
