;;; helia-clock.el --- Clock in and out of helia entries, org-clock style -*- lexical-binding: t; -*-

;; Clocking for Helianthus projects (docs/manual/tasks.md, "Clocking"):
;;
;;  - `helia-clock-in': start the clock on the current entry (or a chosen one);
;;    a clock running elsewhere is closed first.
;;  - `helia-clock-out': stop it; the interval is appended to the entry's
;;    `clock:' list.  With a prefix argument, ask for the end time (for a
;;    clock left running).
;;  - `helia-clock-cancel', `helia-clock-status', `helia-clock-report'.
;;  - `helia-clock-mode-line-mode': a global minor mode showing the running
;;    clock in the mode line, like org-clock: "[helia: Title 0:25]", flagged
;;    when stale.
;;
;; Everything goes through the daemon's `clock.*' methods when one serves
;; the project, else through `helia clock ... --json'.  The running clock lives
;; in the project's `.helia/clock.json', shared by every client, so it survives
;; Emacs, daemon and CLI restarts.

;;; Code:

(require 'helia)

(defcustom helia-clock-update-interval 30
  "Seconds between mode-line updates of the running clock."
  :type 'integer
  :group 'helia)

(defcustom helia-clock-refresh-interval 300
  "Seconds between re-reading the clock state from the project.
Between refreshes the mode line counts locally."
  :type 'integer
  :group 'helia)

(defface helia-clock-mode-line '((t :inherit mode-line-emphasis))
  "Face of the running clock in the mode line."
  :group 'helia)

(defface helia-clock-stale '((t :inherit warning))
  "Face of a stale clock in the mode line."
  :group 'helia)

(defvar helia-clock--status nil
  "Last clock status (a plist as returned by `clock.status'), or nil.")

(defvar helia-clock--root nil
  "Project root of `helia-clock--status'.")

(defvar helia-clock--fetched-at nil
  "`float-time' when `helia-clock--status' was read.")

(defvar helia-clock--timer nil
  "Mode-line update timer of `helia-clock-mode-line-mode'.")

(defvar helia-clock-mode-line-string ""
  "The running clock as shown in the mode line.")
(put 'helia-clock-mode-line-string 'risky-local-variable t)

;;; Transport

(defun helia-clock--cli-args (method params)
  "The `helia clock' argument list for METHOD with PARAMS (an alist)."
  (let ((sub (substring method (length "clock.")))
        (args nil))
    (pcase-dolist (`(,k . ,v) params)
      (when (and v (not (equal k "id")))
        (setq args (append args (list (concat "--" k) (format "%s" v))))))
    (append (list "clock" sub)
            (let ((id (cdr (assoc "id" params)))) (when id (list id)))
            args
            (list "--json"))))

(defun helia-clock--call (root method &optional params)
  "Call clock METHOD with PARAMS (an alist) for project ROOT.
Uses the daemon when reachable, else the CLI.  Returns a plist."
  (if (helia-daemon-reachable-p root)
      (helia--rpc root method params)
    (apply #'helia--cli-json root (helia-clock--cli-args method params))))

;;; Status and the mode line

(defun helia-clock--minutes ()
  "Minutes the running clock has run, counting locally since the last read."
  (let ((m (plist-get helia-clock--status :minutes)))
    (when (numberp m)
      (+ m (floor (/ (- (float-time) (or helia-clock--fetched-at (float-time))) 60))))))

(defun helia-clock--format-minutes (m)
  "M minutes as H:MM."
  (format "%d:%02d" (/ m 60) (% m 60)))

(defun helia-clock--mode-line-text ()
  "The mode-line text for the current status (empty when no clock runs)."
  (let ((s helia-clock--status))
    (if (not (eq (plist-get s :running) t))
        ""
      (let* ((stale (eq (plist-get s :stale) t))
             (name (or (plist-get s :title) (plist-get s :id) "?"))
             (m (helia-clock--minutes))
             (text (format "[helia: %s%s%s]"
                           (truncate-string-to-width name 30 nil nil "…")
                           (if m (concat " " (helia-clock--format-minutes m)) "")
                           (if stale " stale!" ""))))
        (propertize text
                    'face (if stale 'helia-clock-stale 'helia-clock-mode-line)
                    'help-echo (if stale
                                   (format "Stale clock: %s\nmouse-1: helia-clock-out"
                                           (or (plist-get s :reason) ""))
                                 (format "Clocked in to %s since %s\nmouse-1: helia-clock-out"
                                         (plist-get s :id) (plist-get s :start)))
                    'local-map (let ((map (make-sparse-keymap)))
                                 (define-key map [mode-line mouse-1] #'helia-clock-out)
                                 map))))))

(defun helia-clock--update-mode-line ()
  "Recompute `helia-clock-mode-line-string'."
  (setq helia-clock-mode-line-string (helia-clock--mode-line-text))
  (force-mode-line-update t))

(defun helia-clock--set-status (root status)
  "Remember STATUS (a `clock.status' plist) of project ROOT; update the mode line."
  (setq helia-clock--root root
        helia-clock--status status
        helia-clock--fetched-at (float-time))
  (helia-clock--update-mode-line)
  status)

(defun helia-clock-refresh (&optional root)
  "Re-read the clock state of project ROOT (default: the current project)."
  (interactive)
  (let ((root (or root (helia-root) helia-clock--root)))
    (when root
      (helia-clock--set-status root (helia-clock--call root "clock.status")))))

(defun helia-clock--tick ()
  "Timer function: count locally, re-read every `helia-clock-refresh-interval'."
  (condition-case nil
      (if (and helia-clock--root
               (or (null helia-clock--fetched-at)
                   (> (- (float-time) helia-clock--fetched-at) helia-clock-refresh-interval)))
          (helia-clock-refresh helia-clock--root)
        (helia-clock--update-mode-line))
    (error nil)))

;;;###autoload
(define-minor-mode helia-clock-mode-line-mode
  "Show the running helia clock in the mode line."
  :global t
  :group 'helia
  (when helia-clock--timer
    (cancel-timer helia-clock--timer)
    (setq helia-clock--timer nil))
  (if helia-clock-mode-line-mode
      (progn
        (unless (memq 'helia-clock-mode-line-string global-mode-string)
          (setq global-mode-string (append (or global-mode-string '("")) '(helia-clock-mode-line-string))))
        (setq helia-clock--timer (run-with-timer helia-clock-update-interval helia-clock-update-interval
                                              #'helia-clock--tick))
        (ignore-errors (helia-clock-refresh)))
    (setq global-mode-string (delq 'helia-clock-mode-line-string global-mode-string))))

;;; Commands

(defun helia-clock--read-time (prompt)
  "Read a time for --at with PROMPT (HH:MM today, or a full timestamp)."
  (let ((s (string-trim (read-string prompt (format-time-string "%H:%M")))))
    (unless (string-match-p "\\`[0-9]\\{1,2\\}:[0-9]\\{2\\}\\'\\|\\`[0-9]\\{4\\}-" s)
      (user-error "helia: expected HH:MM or YYYY-MM-DDTHH:MM, got %S" s))
    s))

;;;###autoload
(defun helia-clock-in (&optional id at)
  "Start the clock on entry ID (default: the current buffer's entry).
With a prefix argument, ask for the start time AT."
  (interactive (list nil (when current-prefix-arg (helia-clock--read-time "Clock in at: "))))
  (let* ((root (helia-root-or-error))
         (id (or id (helia--current-entry-id) (helia--completing-read-entry-id root "Clock in to: ")))
         (res (helia-clock--call root "clock.in" (list (cons "id" id) (cons "at" at))))
         (closed (plist-get res :closed)))
    (helia-clock-refresh root)
    (unless helia-clock-mode-line-mode (helia-clock-mode-line-mode 1))
    (message "helia: %s%s"
             (if (eq (plist-get res :already) t)
                 (format "already clocked in to %s" id)
               (format "clocked in to %s at %s" id (plist-get res :start)))
             (if closed
                 (format " (clocked out of %s: %s)" (plist-get closed :id)
                         (helia-clock--format-minutes (or (plist-get closed :minutes) 0)))
               ""))
    res))

;;;###autoload
(defun helia-clock-out (&optional at)
  "Stop the running clock and record the interval on its entry.
With a prefix argument, ask for the end time AT (for a clock left running)."
  (interactive (list (when current-prefix-arg (helia-clock--read-time "Clock out at: "))))
  (let* ((root (or (helia-root) helia-clock--root (helia-root-or-error)))
         (res (helia-clock--call root "clock.out" (when at (list (cons "at" at))))))
    (helia-clock-refresh root)
    (helia-clock--revert-entry root (plist-get res :path))
    (message "helia: clocked out of %s (%s)" (plist-get res :id)
             (helia-clock--format-minutes (or (plist-get res :minutes) 0)))
    res))

(defun helia-clock--revert-entry (_root path)
  "Revert an unmodified buffer visiting PATH (the entry clock-out wrote)."
  (let ((buf (and path (find-buffer-visiting path))))
    (when (and buf (not (buffer-modified-p buf)))
      (with-current-buffer buf (revert-buffer t t t)))))

;;;###autoload
(defun helia-clock-cancel ()
  "Discard the running clock without recording it."
  (interactive)
  (let* ((root (or (helia-root) helia-clock--root (helia-root-or-error)))
         (res (helia-clock--call root "clock.cancel"))
         (old (plist-get res :cancelled)))
    (helia-clock-refresh root)
    (message (if old (format "helia: cancelled the clock on %s" (plist-get old :id)) "helia: no clock running"))
    res))

;;;###autoload
(defun helia-clock-status ()
  "Show the running clock."
  (interactive)
  (let* ((root (helia-root-or-error))
         (s (helia-clock-refresh root)))
    (message "%s"
             (cond ((not (eq (plist-get s :running) t)) "helia: no clock running")
                   ((eq (plist-get s :stale) t)
                    (format "helia: stale clock on %s since %s: %s (helia-clock-out with C-u, or helia-clock-cancel)"
                            (plist-get s :id) (plist-get s :start) (plist-get s :reason)))
                   (t (format "helia: clocked in to %s since %s (%s)" (or (plist-get s :title) (plist-get s :id))
                              (plist-get s :start) (helia-clock--format-minutes (or (plist-get s :minutes) 0))))))
    s))

;;;###autoload
(defun helia-clock-report (&optional range by)
  "Show clocked time in RANGE (default \"week\") grouped BY entry, tag or day."
  (interactive
   (list (completing-read "Range: " '("today" "yesterday" "week" "last-week" "month" "last-month" "year" "all")
                          nil t nil nil "week")
         (completing-read "Group by: " '("entry" "tag" "day") nil t nil nil "entry")))
  (let* ((root (helia-root-or-error))
         (r (helia-clock--call root "clock.report" (list (cons "range" (or range "week")) (cons "by" (or by "entry")))))
         (rows (plist-get r :rows))
         (w (apply #'max 5 (mapcar (lambda (x) (length (plist-get x :key))) rows)))
         (buf (get-buffer-create "*helia clock report*")))
    (with-current-buffer buf
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert (format "Clock report by %s (%s .. %s)\n\n" (plist-get r :by)
                        (or (plist-get r :from) "…") (or (plist-get r :to) "…")))
        (dolist (row rows)
          (insert (format (format "%%-%ds  %%7s  %%s\n" w) (plist-get row :key)
                          (helia-clock--format-minutes (plist-get row :minutes)) (or (plist-get row :title) ""))))
        (insert (format (format "%%-%ds  %%7s\n" w) "Total" (helia-clock--format-minutes (or (plist-get r :total) 0)))))
      (goto-char (point-min))
      (special-mode))
    (display-buffer buf)
    r))

(provide 'helia-clock)
;;; helia-clock.el ends here
