;;; helia-preview.el --- Inline math and island previews for helia-mode -*- lexical-binding: t -*-

;; Copyright (C) 2026 the helia authors
;; SPDX-License-Identifier: 0BSD

;; Author: helia authors
;; Version: 0.1.0
;; Package-Requires: ((emacs "28.1"))
;; Keywords: languages, tex, tools
;; URL: https://example.invalid/helia

;;; Commentary:

;; Inline previews of typst math ($..$ and $ .. $), typst islands and
;; cached extern islands (LaTeX, TikZ, ...) in `helia-mode' buffers: the helia
;; counterpart of org-mode's `org-latex-preview'.  Each fragment is
;; covered by an overlay whose `display' is an SVG image rendered by the
;; helia daemon (`render.fragments'), with the source in `help-echo'.
;;
;; Everything is asynchronous: requests go out with
;; `helia-daemon-request-async' and are applied from the process filter, so
;; the UI never waits for typst.  The daemon locates fragments from an
;; incrementally reparsed typst syntax tree; `helia-preview-auto-mode'
;; sends only the edits made since the last request (debounced on idle)
;; and receives a splice of the fragment list, so an edit inside one
;; formula re-renders that formula only.  SVGs are cached here by content
;; hash (and optionally on disk), so undo, redo and reopening files are
;; instant; the hashes we hold are sent along so the daemon skips them.
;; Fragments in the visible window are typeset first; the rest stream in
;; as notifications.
;;
;; Without a daemon, `helia render-fragments FILE --json' is run
;; asynchronously instead (whole-buffer requests only).
;;
;; Commands: `helia-preview-dwim' (C-c C-x C-l), `helia-preview-buffer',
;; `helia-preview-region', `helia-preview-fragment-at-point',
;; `helia-preview-clear', `helia-preview-auto-mode'.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'seq)
(require 'color)
(require 'helia-daemon)
(require 'helia)

(defgroup helia-preview nil
  "Inline previews of math and islands in helia buffers."
  :group 'helia
  :prefix "helia-preview-")

(defcustom helia-preview-scale 1.0
  "Scale factor of preview images relative to the default font size."
  :type 'number
  :group 'helia-preview)

(defcustom helia-preview-kinds '("math" "display" "typst" "extern")
  "Fragment kinds to preview.
Any of \"math\" (inline $..$), \"display\" ($ .. $), \"typst\"
\(typst islands) and \"extern\" (command extern islands such as
LaTeX and TikZ, shown only when their result is cached)."
  :type '(set (const "math") (const "display") (const "typst") (const "extern"))
  :group 'helia-preview)

(defcustom helia-preview-foreground 'auto
  "Color of previews: `auto' (the default face's foreground) or a color."
  :type '(choice (const :tag "Default face foreground" auto) color)
  :group 'helia-preview)

(defcustom helia-preview-background nil
  "Background painted behind previews.
nil (transparent, the default), `auto' (the default face's
background, useful when images are shown on a highlighted line)
or a color."
  :type '(choice (const :tag "Transparent" nil) (const :tag "Default face background" auto) color)
  :group 'helia-preview)

(defcustom helia-preview-idle-delay 0.2
  "Seconds of idle time before `helia-preview-auto-mode' sends pending edits."
  :type 'number
  :group 'helia-preview)

(defcustom helia-preview-cache-size 4000
  "Maximum number of rendered fragments kept in memory."
  :type 'integer
  :group 'helia-preview)

(defcustom helia-preview-cache-directory nil
  "Where rendered fragments are persisted across sessions.
nil (memory only), `project' (`.helia/preview-cache/' under the
project root) or a directory name."
  :type '(choice (const :tag "Memory only" nil)
                 (const :tag "Under the project's .helia directory" project)
                 directory)
  :group 'helia-preview)

(defcustom helia-preview-have-limit 4000
  "Maximum number of cached hashes announced to the daemon per request."
  :type 'integer
  :group 'helia-preview)

(defcustom helia-preview-run-externs nil
  "When non-nil, run command externs without a cached result (slow)."
  :type 'boolean
  :group 'helia-preview)

(defface helia-preview-error
  '((((supports :underline (:style wave))) :underline (:style wave :color "Red1"))
    (t :inherit error))
  "Face of fragments that failed to render."
  :group 'helia-preview)

(defface helia-preview-pending
  '((t :inherit shadow))
  "Face of extern islands whose result is not cached yet."
  :group 'helia-preview)

;;; State

(defvar helia-preview--cache (make-hash-table :test 'equal)
  "Rendered fragments by hash.
Plists (:svg :width :height :baseline :error :image).")

(defvar helia-preview--cache-order nil
  "Hashes in insertion order (newest first), for eviction.")

(defvar helia-preview--disk-index (make-hash-table :test 'equal)
  "Directory -> hash table of hashes persisted there (loaded lazily).")

(defvar helia-preview--buffers (make-hash-table :test 'equal)
  "Session key -> buffer, for progress notifications.")

(defvar helia-preview--counter 0
  "Counter for session keys.")

(defvar-local helia-preview--key nil "This buffer's session key.")
(defvar-local helia-preview--ovs [] "Preview overlays in the order of the daemon's fragment list.")
(defvar-local helia-preview--version 0 "Version of the text last sent.")
(defvar-local helia-preview--list-version nil "Version of the fragment list the overlays show.")
(defvar-local helia-preview--edits nil "Edits since the last request, newest first.")
(defvar-local helia-preview--synced nil
  "Non-nil when the daemon session text is the buffer text.
Modulo the edits in `helia-preview--edits'.")
(defvar-local helia-preview--before nil "State saved by `helia-preview--before-change'.")
(defvar-local helia-preview--timer nil "Idle timer of `helia-preview-auto-mode'.")
(defvar-local helia-preview--inflight 0 "Requests sent and not yet answered.")
(defvar-local helia-preview--streaming nil "Non-nil while progress notifications are expected.")
(defvar-local helia-preview--waiting nil "Hash -> overlays waiting for a streamed SVG.")
(defvar-local helia-preview--hidden nil "Overlays whose image waits for point to leave them.")
(defvar-local helia-preview--last-stats nil "The `stats' of the last applied response.")
(defvar-local helia-preview--proc nil "The process the last request went to (for `helia-preview-wait').")

(defvar helia-preview-auto-mode)

;;; Small helpers

(defun helia-preview--byte (pos)
  "0-based UTF-8 byte offset of buffer position POS."
  (1- (position-bytes pos)))

(defun helia-preview--pos (byte)
  "Buffer position of 0-based UTF-8 byte offset BYTE (clamped)."
  (save-restriction
    (widen)
    (or (byte-to-position (1+ (max 0 byte))) (point-max))))

(defun helia-preview--hex (color)
  "COLOR as #rrggbb, or nil if unknown."
  (when-let* ((rgb (and (stringp color) (not (string-prefix-p "unspecified" color))
                        (color-values color))))
    (apply #'format "#%02x%02x%02x" (mapcar (lambda (c) (/ c 256)) rgb))))

(defun helia-preview--foreground ()
  "The preview foreground as #rrggbb."
  (or (if (eq helia-preview-foreground 'auto)
          (helia-preview--hex (face-foreground 'default nil t))
        (helia-preview--hex helia-preview-foreground))
      "#000000"))

(defun helia-preview--background ()
  "The preview background as #rrggbb, or nil."
  (pcase helia-preview-background
    ('nil nil)
    ('auto (helia-preview--hex (face-background 'default nil t)))
    (c (helia-preview--hex c))))

(defun helia-preview--font-px ()
  "Pixel size of the default font (16 when unknown, as in batch mode)."
  (or (ignore-errors
        (and (display-graphic-p)
             (let ((info (font-info (face-font 'default))))
               (and info (> (aref info 2) 0) (aref info 2)))))
      16))

(defun helia-preview--ascent (height baseline)
  "Image :ascent for an image HEIGHT pixels high with BASELINE pixels below.
BASELINE is the distance from the image bottom up to the text
baseline, as the daemon reports it for inline math; without one
the image is centered."
  (if (and (numberp height) (numberp baseline) (> height 0))
      (max 0 (min 100 (round (* 100.0 (/ (- height baseline) (float height))))))
    'center))

(defun helia-preview--session-key ()
  "This buffer's session key (created on first use)."
  (or helia-preview--key
      (let ((k (format "emacs-%d-%d" (emacs-pid) (cl-incf helia-preview--counter))))
        (puthash k (current-buffer) helia-preview--buffers)
        (add-hook 'kill-buffer-hook #'helia-preview--kill nil t)
        (setq helia-preview--key k))))

(defun helia-preview--entry-id ()
  "Entry ID of this buffer's file, or nil."
  (and buffer-file-name (string-match-p "\\.\\(?:hel\\|fx\\)\\'" buffer-file-name)
       (file-name-base buffer-file-name)))

(defun helia-preview--root ()
  "Project root of this buffer, or nil."
  (helia-root (if buffer-file-name (file-name-directory buffer-file-name) default-directory)))

(defun helia-preview--socket ()
  "Socket of a reachable daemon for this buffer's project, or nil."
  (when-let* ((root (helia-preview--root)))
    (let ((s (helia--socket-path root)))
      (and (helia-daemon-available-p s) s))))

(defun helia-preview--text ()
  "The whole buffer text, without properties."
  (save-restriction (widen) (buffer-substring-no-properties (point-min) (point-max))))

;;; Cache

(defun helia-preview--cache-dir ()
  "The persistent cache directory, or nil."
  (pcase helia-preview-cache-directory
    ('nil nil)
    ;; `forest' is the value's name before the rename.
    ((or 'project 'forest)
     (when-let* ((root (helia-preview--root)))
       (expand-file-name ".helia/preview-cache/" root)))
    (d (file-name-as-directory (expand-file-name d)))))

(defun helia-preview--disk-hashes (dir)
  "Hash table of the hashes persisted in DIR."
  (or (gethash dir helia-preview--disk-index)
      (let ((tbl (make-hash-table :test 'equal)))
        (when (file-directory-p dir)
          (dolist (f (directory-files dir nil "\\.eld\\'" t))
            (puthash (file-name-sans-extension f) t tbl)))
        (puthash dir tbl helia-preview--disk-index))))

(defun helia-preview--cache-put (hash data &optional dir)
  "Remember DATA (a rendered-fragment plist) under HASH; persist to DIR."
  (unless (gethash hash helia-preview--cache)
    (push hash helia-preview--cache-order))
  (puthash hash data helia-preview--cache)
  (when (> (hash-table-count helia-preview--cache) helia-preview-cache-size)
    (let* ((keep (/ helia-preview-cache-size 2))
           (tail (nthcdr keep helia-preview--cache-order)))
      (dolist (h tail) (remhash h helia-preview--cache))
      (setq helia-preview--cache-order (seq-take helia-preview--cache-order keep))))
  (when (and dir (plist-get data :svg) (not (gethash hash (helia-preview--disk-hashes dir))))
    (ignore-errors
      (make-directory dir t)
      (let ((print-length nil) (print-level nil)
            (coding-system-for-write 'utf-8-unix))
        (with-temp-file (expand-file-name (concat hash ".eld") dir)
          (prin1 (list :svg (plist-get data :svg) :width (plist-get data :width)
                       :height (plist-get data :height) :baseline (plist-get data :baseline))
                 (current-buffer))))
      (puthash hash t (helia-preview--disk-hashes dir)))))

(defun helia-preview--cache-get (hash &optional dir)
  "Rendered fragment of HASH from memory, or from DIR."
  (or (gethash hash helia-preview--cache)
      (when (and dir (gethash hash (helia-preview--disk-hashes dir)))
        (let ((data (ignore-errors
                      (with-temp-buffer
                        (let ((coding-system-for-read 'utf-8-unix))
                          (insert-file-contents (expand-file-name (concat hash ".eld") dir)))
                        (read (current-buffer))))))
          (when (plist-get data :svg)
            (helia-preview--cache-put hash data)
            data)))))

(defun helia-preview--have (dir)
  "Vector of hashes we can show without the daemon sending an SVG."
  (let ((out nil) (n 0))
    (catch 'full
      (dolist (h helia-preview--cache-order)
        (when (plist-get (gethash h helia-preview--cache) :svg)
          (push h out)
          (when (>= (cl-incf n) helia-preview-have-limit) (throw 'full nil))))
      (when dir
        (maphash (lambda (h _)
                   (unless (gethash h helia-preview--cache)
                     (push h out)
                     (when (>= (cl-incf n) helia-preview-have-limit) (throw 'full nil))))
                 (helia-preview--disk-hashes dir))))
    (vconcat out)))

(defun helia-preview--image (hash data)
  "The image of DATA (cached in DATA under :image) for HASH."
  (or (plist-get data :image)
      (let ((img (create-image (plist-get data :svg) 'svg t
                               :ascent (helia-preview--ascent (plist-get data :height)
                                                           (plist-get data :baseline))
                               :scale 1.0)))
        (puthash hash (plist-put data :image img) helia-preview--cache)
        img)))

;;; Overlays

(defun helia-preview--overlays (&optional beg end)
  "Preview overlays between BEG and END (default: the whole buffer)."
  (save-restriction
    (widen)
    (seq-filter (lambda (o) (overlay-get o 'helia-preview))
                (overlays-in (or beg (point-min)) (or end (point-max))))))

(defun helia-preview--delete (ov)
  "Delete preview overlay OV."
  (when (overlayp ov) (delete-overlay ov)))

(defun helia-preview--modified (ov after &rest _)
  "Modification hook: editing inside a preview removes it (as in org)."
  (when after (delete-overlay ov)))

(defun helia-preview--show (ov)
  "Show OV's image now (it waited for point to leave)."
  (when-let* ((img (overlay-get ov 'helia-preview-image)))
    (overlay-put ov 'display img)))

(defun helia-preview--fill (ov hash data)
  "Show rendered DATA (for HASH) on overlay OV."
  (overlay-put ov 'face nil)
  (cond
   ((plist-get data :error)
    (overlay-put ov 'display nil)
    (overlay-put ov 'helia-preview-error (plist-get data :error))
    (overlay-put ov 'face 'helia-preview-error)
    (overlay-put ov 'help-echo (concat "helia: " (plist-get data :error))))
   ((plist-get data :pending)
    (overlay-put ov 'display nil)
    (overlay-put ov 'face 'helia-preview-pending)
    (overlay-put ov 'help-echo "helia: extern result not cached (build the project, or set `helia-preview-run-externs')"))
   ((plist-get data :svg)
    (let ((img (helia-preview--image hash data)))
      (overlay-put ov 'helia-preview-image img)
      (overlay-put ov 'helia-preview-error nil)
      (overlay-put ov 'help-echo (buffer-substring-no-properties (overlay-start ov) (overlay-end ov)))
      (if (and helia-preview-auto-mode
               (> (point) (overlay-start ov)) (< (point) (overlay-end ov)))
          ;; Point is inside (typing in it): show when point leaves.
          (progn (overlay-put ov 'display nil) (push ov helia-preview--hidden))
        (overlay-put ov 'display img))))))

(defun helia-preview--wait-for (ov hash)
  "Register OV to be filled when HASH is streamed in."
  (unless helia-preview--waiting (setq helia-preview--waiting (make-hash-table :test 'equal)))
  (puthash hash (cons ov (gethash hash helia-preview--waiting)) helia-preview--waiting))

(defun helia-preview--data (item dir)
  "Rendered data of response ITEM (caching it), or nil if deferred."
  (let ((hash (plist-get item :hash)))
    (cond
     ((or (plist-get item :svg) (plist-get item :error))
      (let ((data (list :svg (plist-get item :svg) :width (plist-get item :width)
                        :height (plist-get item :height) :baseline (plist-get item :baseline)
                        :error (plist-get item :error))))
        (if (plist-get item :error) data (helia-preview--cache-put hash data dir) data)))
     ((plist-get item :pending) (list :pending t))
     (t (helia-preview--cache-get hash dir)))))

(defun helia-preview--make (item dir &optional ov)
  "Create (or reuse OV for) an overlay showing ITEM, a response fragment."
  (let* ((beg (helia-preview--pos (plist-get item :start)))
         (end (helia-preview--pos (plist-get item :end)))
         (hash (plist-get item :hash))
         (ov (or ov (make-overlay beg end nil t nil))))
    (overlay-put ov 'helia-preview t)
    (overlay-put ov 'evaporate t)
    (overlay-put ov 'helia-preview-hash hash)
    (overlay-put ov 'helia-preview-kind (plist-get item :kind))
    (overlay-put ov 'modification-hooks '(helia-preview--modified))
    (if-let* ((data (helia-preview--data item dir)))
        (helia-preview--fill ov hash data)
      (overlay-put ov 'display nil)
      (helia-preview--wait-for ov hash))
    ov))

(defun helia-preview--reconcile (items dir &optional beg end)
  "Make the overlays between BEG and END show ITEMS; return them in order.
An overlay already covering an item's range is kept, and its image
is replaced only when the hash changed."
  (unless (or beg end)
    ;; A full list re-registers everything still to be streamed.
    (setq helia-preview--waiting nil))
  (let ((old (make-hash-table :test 'equal))
        (keep (make-hash-table :test 'eq))
        (out nil))
    (dolist (o (helia-preview--overlays beg end))
      (puthash (cons (overlay-start o) (overlay-end o)) o old))
    (dolist (item items)
      (let* ((b (helia-preview--pos (plist-get item :start)))
             (e (helia-preview--pos (plist-get item :end)))
             (o (gethash (cons b e) old)))
        (cond
         ((and o (equal (overlay-get o 'helia-preview-hash) (plist-get item :hash))
               (or (overlay-get o 'display) (overlay-get o 'face)
                   (memq o helia-preview--hidden)))
          (puthash o t keep) (push o out))
         (t (let ((n (helia-preview--make item dir o)))
              (puthash n t keep) (push n out))))))
    (maphash (lambda (_ o) (unless (gethash o keep) (delete-overlay o))) old)
    (nreverse out)))

(defun helia-preview--apply (res kind dir &optional beg end)
  "Apply response RES of a request of KIND (`full', `edits' or `range')."
  (let ((items (plist-get res :fragments))
        (splice (plist-get res :splice)))
    (pcase kind
      ('range
       (helia-preview--reconcile items dir beg end)
       ;; The overlays no longer match the daemon's list.
       (setq helia-preview--list-version nil))
      (_
       (if (and splice (<= (+ (nth 0 splice) (nth 1 splice)) (length helia-preview--ovs)))
           (let* ((p (nth 0 splice)) (d (nth 1 splice)) (old helia-preview--ovs))
             (cl-loop for i from p below (+ p d) do (helia-preview--delete (aref old i)))
             (setq helia-preview--ovs
                   (vconcat (seq-subseq old 0 p)
                            (mapcar (lambda (it) (helia-preview--make it dir)) items)
                            (seq-subseq old (+ p d)))))
         (setq helia-preview--ovs (vconcat (helia-preview--reconcile items dir))))
       (setq helia-preview--list-version (plist-get res :version))))
    (setq helia-preview--last-stats (plist-get res :stats))
    ;; Streamed SVGs may have arrived before this response: wait only for
    ;; what is still missing.
    (setq helia-preview--streaming
          (and helia-preview--waiting (> (hash-table-count helia-preview--waiting) 0)))))

;;; Requests

(defun helia-preview--params (&rest extra)
  "Common `render.fragments' params, plus EXTRA (an alist)."
  (append
   (list (cons "buffer" (helia-preview--session-key))
         (cons "id" (helia-preview--entry-id))
         (cons "kinds" (vconcat helia-preview-kinds))
         (cons "color" (helia-preview--foreground))
         (cons "size" (helia-preview--font-px))
         (cons "scale" helia-preview-scale)
         (cons "stream" t))
   (when-let* ((bg (helia-preview--background))) (list (cons "background" bg)))
   (when helia-preview-run-externs (list (cons "run" t)))
   (when-let* ((win (get-buffer-window (current-buffer) t)))
     (list (cons "priority" (vector (helia-preview--byte (window-start win))
                                    (helia-preview--byte (min (point-max) (window-end win t)))))))
   extra))

(defun helia-preview--send (kind &optional beg end sync)
  "Send a request of KIND: `full' (whole text), `edits' or `range' (BEG..END).
With SYNC, the daemon also takes the text as the entry's overlay."
  (let ((socket (helia-preview--socket)))
    (if (not socket)
        (helia-preview--send-cli kind beg end)
      (let* ((buf (current-buffer))
             (dir (helia-preview--cache-dir))
             (kind (if (and (eq kind 'edits) (not helia-preview--synced)) 'full kind))
             (base helia-preview--version)
             (version (cl-incf helia-preview--version))
             (params
              (pcase kind
                ('edits
                 (helia-preview--params
                  (cons "edits" (vconcat (reverse helia-preview--edits)))
                  (cons "base" base) (cons "version" version)
                  (cons "list" (or helia-preview--list-version -1))))
                (_
                 (apply #'helia-preview--params
                        (cons "text" (helia-preview--text))
                        (cons "version" version)
                        (cons "have" (helia-preview--have dir))
                        (append
                         (when (eq kind 'range)
                           (list (cons "range" (vector (helia-preview--byte beg) (helia-preview--byte end)))))
                         (when sync (list (cons "sync" t)))))))))
        (setq helia-preview--edits nil
              helia-preview--synced t)
        (cl-incf helia-preview--inflight)
        (setq helia-preview--proc (helia-daemon--conn-process (helia-daemon--get-connection socket)))
        (helia-daemon-request-async
         socket "render.fragments" params
         (lambda (res)
           (when (buffer-live-p buf)
             (with-current-buffer buf
               (cl-decf helia-preview--inflight)
               (helia-preview--handle res kind version dir beg end))))
         (lambda (err)
           (when (buffer-live-p buf)
             (with-current-buffer buf
               (cl-decf helia-preview--inflight)
               (setq helia-preview--synced nil)
               (message "helia-preview: %s" (plist-get err :message))))))))))

(defun helia-preview--handle (res kind version dir beg end)
  "Handle response RES to request VERSION of KIND."
  ;; SVGs are useful even when the response is stale.
  (dolist (it (plist-get res :fragments))
    (when (plist-get it :svg) (helia-preview--data it dir)))
  (cond
   ((plist-get res :resync)
    (setq helia-preview--synced nil)
    (when (= version helia-preview--version) (helia-preview--send 'full)))
   ((or (/= version helia-preview--version) helia-preview--edits)
    ;; The buffer changed since: offsets are stale.  The next request
    ;; carries the edits; the daemon then sends a full list.
    nil)
   (t (helia-preview--apply res kind dir beg end)
      (when (and (eq kind 'range) (null (plist-get res :fragments)) (eq beg end))
        (message "helia-preview: no fragment at point")))))

(defun helia-preview--on-notification (socket method params)
  "Handle `render.fragments.progress' from SOCKET (METHOD, PARAMS)."
  (ignore socket)
  (when (equal method "render.fragments.progress")
    (let ((buf (gethash (plist-get params :buffer) helia-preview--buffers)))
      (when (buffer-live-p buf)
        (with-current-buffer buf
          (let ((dir (helia-preview--cache-dir)))
            (dolist (it (plist-get params :items))
              (let* ((hash (plist-get it :hash))
                     (data (helia-preview--data it dir)))
                (when (and data helia-preview--waiting)
                  (dolist (ov (gethash hash helia-preview--waiting))
                    (when (overlay-buffer ov) (helia-preview--fill ov hash data)))
                  (remhash hash helia-preview--waiting)))))
          (when (or (eq (plist-get params :done) t)
                    (null helia-preview--waiting)
                    (= (hash-table-count helia-preview--waiting) 0))
            (setq helia-preview--streaming nil)))))))

(add-hook 'helia-daemon-notification-functions #'helia-preview--on-notification)

;;; CLI fallback

(defun helia-preview--send-cli (kind &optional beg end)
  "Run `helia render-fragments' asynchronously for a request of KIND."
  (let* ((root (or (helia-preview--root) (user-error "helia-preview: not inside a project")))
         (buf (current-buffer))
         (dir (helia-preview--cache-dir))
         (file (or buffer-file-name (expand-file-name "untitled.hel" root)))
         (version (cl-incf helia-preview--version))
         (out (generate-new-buffer " *helia-preview-cli*"))
         (default-directory root)
         (args (append (list "render-fragments" file "--json" "--stdin"
                             "--color" (helia-preview--foreground)
                             "--size" (number-to-string (helia-preview--font-px))
                             "--scale" (number-to-string helia-preview-scale)
                             "--kinds" (string-join helia-preview-kinds ","))
                       (when-let* ((bg (helia-preview--background))) (list "--background" bg))
                       (when helia-preview-run-externs (list "--run"))))
         (proc (make-process
                :name "helia-preview-cli" :buffer out :noquery t
                :command (cons helia-executable args)
                :connection-type 'pipe
                :coding 'utf-8-unix
                :stderr (get-buffer-create " *helia-preview-cli-stderr*")
                :sentinel
                (lambda (p _event)
                  (unless (process-live-p p)
                    (unwind-protect
                        (when (buffer-live-p buf)
                          (with-current-buffer buf
                            (cl-decf helia-preview--inflight)
                            (if (/= (process-exit-status p) 0)
                                (message "helia-preview: `helia render-fragments' failed (%s)" (process-exit-status p))
                              (let ((res (with-current-buffer out
                                           (json-parse-string (buffer-string) :object-type 'plist
                                                              :array-type 'list :null-object nil
                                                              :false-object :json-false))))
                                (setq helia-preview--synced nil)
                                (helia-preview--handle (plist-put res :version version)
                                                    (if (eq kind 'range) 'range 'full)
                                                    version dir beg end)))))
                      (kill-buffer out)))))))
    (setq helia-preview--edits nil helia-preview--proc proc)
    (cl-incf helia-preview--inflight)
    (process-send-string proc (helia-preview--text))
    (process-send-eof proc)
    proc))

;;; Edit tracking (helia-preview-auto-mode)

(defun helia-preview--before-change (beg end)
  "Remember the byte extent of the region BEG..END about to change."
  (setq helia-preview--before (list beg end (position-bytes end))))

(defun helia-preview--after-change (beg end old-len)
  "Record the edit BEG..END (replacing OLD-LEN chars) in UTF-8 bytes."
  (let ((bc helia-preview--before))
    (setq helia-preview--before nil)
    (if (not (and bc helia-preview--synced (<= (nth 0 bc) beg)))
        (setq helia-preview--synced nil)
      ;; Text between the changed part and the before-change END is
      ;; unchanged; it now starts at END.
      (let ((k (- (nth 1 bc) (+ beg old-len))))
        (if (or (< k 0) (> (+ end k) (1+ (buffer-size))))
            (setq helia-preview--synced nil)
          (save-restriction
            (widen)
            (let* ((sb (helia-preview--byte beg))
                   (old-end (- (1- (nth 2 bc)) (- (position-bytes (+ end k)) (position-bytes end)))))
              (push (list :start sb :end old-end :text (buffer-substring-no-properties beg end))
                    helia-preview--edits)))))))
  (helia-preview--schedule))

(defun helia-preview--schedule ()
  "(Re)start the idle timer that flushes edits."
  (when helia-preview--timer (cancel-timer helia-preview--timer))
  (setq helia-preview--timer
        (run-with-idle-timer helia-preview-idle-delay nil #'helia-preview--flush (current-buffer))))

(defun helia-preview--flush (buf)
  "Send BUF's pending edits."
  (when (buffer-live-p buf)
    (with-current-buffer buf
      (setq helia-preview--timer nil)
      (when (and helia-preview-auto-mode (or helia-preview--edits (not helia-preview--synced)))
        (helia-preview--send 'edits)))))

(defun helia-preview--post-command ()
  "Show images that waited for point to leave their fragment."
  (when helia-preview--hidden
    (setq helia-preview--hidden
          (seq-filter (lambda (ov)
                        (cond
                         ((not (overlay-buffer ov)) nil)
                         ((and (> (point) (overlay-start ov)) (< (point) (overlay-end ov))) t)
                         (t (helia-preview--show ov) nil)))
                      helia-preview--hidden))))

(defun helia-preview--after-save ()
  "Re-render after saving (islands are re-elaborated from the saved text)."
  (helia-preview--send 'full nil nil t))

(defun helia-preview--kill ()
  "Forget this buffer's daemon session."
  (when helia-preview--key
    (remhash helia-preview--key helia-preview--buffers)
    (let ((key helia-preview--key))
      (ignore-errors
        (when-let* ((socket (helia-preview--socket)))
          (helia-daemon-request-async socket "render.close" (list (cons "buffer" key)) #'ignore #'ignore))))))

;;; Commands

;;;###autoload
(defun helia-preview-buffer ()
  "Preview every fragment of the buffer (visible ones first)."
  (interactive)
  (helia-preview--send 'full))

;;;###autoload
(defun helia-preview-region (beg end)
  "Preview the fragments between BEG and END."
  (interactive "r")
  (helia-preview--send 'range beg end))

;;;###autoload
(defun helia-preview-fragment-at-point ()
  "Preview the fragment at point."
  (interactive)
  (helia-preview--send 'range (point) (point)))

;;;###autoload
(defun helia-preview-clear (&optional beg end)
  "Remove previews between BEG and END (interactively: the region, or all)."
  (interactive (if (use-region-p) (list (region-beginning) (region-end)) (list nil nil)))
  (mapc #'delete-overlay (helia-preview--overlays beg end))
  (setq helia-preview--list-version nil helia-preview--hidden nil)
  (unless (or beg end) (setq helia-preview--ovs [])))

;;;###autoload
(defun helia-preview-dwim (&optional arg)
  "Toggle previews, like `org-latex-preview'.
With an active region, preview it.  With \\[universal-argument],
remove every preview; with \\[universal-argument] \\[universal-argument],
preview the whole buffer.  On a preview, remove it.  Otherwise
preview the fragment at point, or the whole buffer when there are
no previews yet."
  (interactive "P")
  (cond
   ((equal arg '(4)) (helia-preview-clear))
   ((equal arg '(16)) (helia-preview-buffer))
   ((use-region-p) (helia-preview-region (region-beginning) (region-end)))
   ((helia-preview--overlays (point) (min (point-max) (1+ (point))))
    (helia-preview-clear (point) (min (point-max) (1+ (point)))))
   ((helia-preview--overlays) (helia-preview-fragment-at-point))
   (t (helia-preview-buffer))))

;;;###autoload
(define-minor-mode helia-preview-auto-mode
  "Keep fragment previews up to date while editing.
Edits are sent to the daemon after `helia-preview-idle-delay' seconds
of idle time; only fragments whose source changed are re-rendered,
and a fragment is shown as an image only once point leaves it.
Saving re-renders the buffer (and its islands)."
  :lighter " HeliaPrev"
  :group 'helia-preview
  (if helia-preview-auto-mode
      (progn
        (add-hook 'before-change-functions #'helia-preview--before-change nil t)
        (add-hook 'after-change-functions #'helia-preview--after-change nil t)
        (add-hook 'post-command-hook #'helia-preview--post-command nil t)
        (add-hook 'after-save-hook #'helia-preview--after-save nil t)
        (setq helia-preview--synced nil)
        (helia-preview-buffer))
    (remove-hook 'before-change-functions #'helia-preview--before-change t)
    (remove-hook 'after-change-functions #'helia-preview--after-change t)
    (remove-hook 'post-command-hook #'helia-preview--post-command t)
    (remove-hook 'after-save-hook #'helia-preview--after-save t)
    (when helia-preview--timer (cancel-timer helia-preview--timer) (setq helia-preview--timer nil))
    (setq helia-preview--synced nil helia-preview--edits nil)))

(defun helia-preview-wait (&optional timeout)
  "Wait until this buffer's previews are complete, at most TIMEOUT seconds.
For tests and scripts; interactive use never needs to wait.
Return non-nil if everything arrived."
  (let ((deadline (+ (float-time) (or timeout 30)))
        (buf (current-buffer)))
    (while (and (< (float-time) deadline)
                (with-current-buffer buf
                  (or (> helia-preview--inflight 0) helia-preview--streaming
                      (and helia-preview--timer (or helia-preview--edits (not helia-preview--synced))))))
      (with-current-buffer buf
        (when (and helia-preview--timer (= helia-preview--inflight 0))
          (cancel-timer helia-preview--timer)
          (helia-preview--flush buf)))
      ;; Wait on the process itself: with nil, `accept-process-output'
      ;; sleeps the whole timeout even when output arrives.
      (let ((p (buffer-local-value 'helia-preview--proc buf)))
        (accept-process-output (and (processp p) (process-live-p p) p) 0.01)))
    (with-current-buffer buf
      (and (= helia-preview--inflight 0) (not helia-preview--streaming)))))

(provide 'helia-preview)

;;; helia-preview.el ends here
