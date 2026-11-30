;;; helia-sync.el --- Live buffers for a synced helia tree -*- lexical-binding: t; -*-

;; In a tree kept in sync by `helia sync run' (docs/manual/sync.md),
;; `helia-sync-mode' hands the buffer to the replica instead of saving it:
;; after a pause in typing (and on save) it sends the buffer together with
;; the text it was based on, and shows the merged result the replica wrote.
;; A change from another device is merged into the buffer the same way,
;; keeping point, so an edit here and an edit elsewhere never overwrite each
;; other, even when the buffer has unsaved changes.
;;
;; Enable it for every file in synced trees with
;;   (add-hook 'find-file-hook #'helia-sync-maybe-enable)

;;; Code:

(require 'json)
(require 'subr-x)

(defgroup helia-sync nil
  "Live buffers for a synced helia tree."
  :group 'tools)

(defcustom helia-sync-idle 0.4
  "Seconds of idleness after an edit before the buffer is synced."
  :type 'number)

(defcustom helia-sync-poll 0.5
  "Seconds between checks for changes written by the replica."
  :type 'number)

(defcustom helia-sync-timeout 5
  "Seconds to wait for the replica to answer."
  :type 'number)

(defvar-local helia-sync--base nil
  "The text the buffer last had from the replica.")
(defvar-local helia-sync--root nil)
(defvar-local helia-sync--timer nil)
(defvar-local helia-sync--busy nil
  "Non-nil while a request is out: timers that run while waiting for the
reply must not send the same edit again.")
(defvar helia-sync--poll-timer nil)

(defun helia-sync--find-root (file)
  "The synced tree containing FILE, if a replica runs there."
  (when-let* ((dir (locate-dominating-file file ".helia/sync/socket")))
    (expand-file-name dir)))

(defun helia-sync--socket (root)
  (let ((pointer (expand-file-name ".helia/sync/socket" root)))
    (when (file-readable-p pointer)
      (with-temp-buffer
        (insert-file-contents pointer)
        (string-trim (buffer-string))))))

(defun helia-sync--request (root request)
  "Send REQUEST (an alist) to the replica of ROOT; its reply, or nil."
  (when-let* ((socket (helia-sync--socket root))
              ((file-exists-p socket)))
    (let* ((buf (generate-new-buffer " *helia-sync-reply*"))
           (proc (condition-case nil
                     (make-network-process :name "helia-sync" :family 'local
                                           :service socket :buffer buf
                                           :coding 'binary :noquery t)
                   (error nil))))
      (unwind-protect
          (when proc
            (process-send-string proc (concat (json-serialize request) "\n"))
            (with-current-buffer buf
              (let ((deadline (+ (float-time) helia-sync-timeout)))
                (while (and (not (save-excursion
                                   (goto-char (point-min))
                                   (search-forward "\n" nil t)))
                            (process-live-p proc)
                            (< (float-time) deadline))
                  (accept-process-output proc 0.05)))
              (let ((reply (decode-coding-string (buffer-string) 'utf-8)))
                (unless (string-empty-p (string-trim reply))
                  (json-parse-string reply :object-type 'alist
                                     :false-object nil)))))
        (when proc (delete-process proc))
        (kill-buffer buf)))))

(defun helia-sync--read (file)
  "The contents of FILE, or the empty string."
  (if (file-exists-p file)
      (with-temp-buffer
        (insert-file-contents file)
        (buffer-string))
    ""))

(defun helia-sync--text ()
  (save-restriction
    (widen)
    (buffer-substring-no-properties (point-min) (point-max))))

(defun helia-sync--replace (new)
  "Make the buffer read NEW, changing as little as possible (point stays)."
  (let ((src (generate-new-buffer " *helia-sync-new*")))
    (unwind-protect
        (progn
          (with-current-buffer src (insert new))
          (save-restriction
            (widen)
            (let ((inhibit-read-only t))
              (replace-buffer-contents src 0.5 1000))))
      (kill-buffer src))))

(defun helia-sync--settle (text)
  "The buffer and the file on disk both read TEXT."
  (setq helia-sync--base text)
  (set-visited-file-modtime)
  (set-buffer-modified-p nil))

(defun helia-sync-push ()
  "Send the buffer to the replica and show the merged result.
Return non-nil when the replica took it."
  (interactive)
  (when (and helia-sync-mode helia-sync--base (not helia-sync--busy))
    (let ((text (helia-sync--text))
          (helia-sync--busy t))
      (if (string= text helia-sync--base)
          (progn (set-buffer-modified-p nil) t)
        (let* ((rel (file-relative-name buffer-file-name helia-sync--root))
               (reply (helia-sync--request
                       helia-sync--root
                       `((op . "edit") (path . ,rel)
                         (base . ,helia-sync--base) (text . ,text)))))
          (cond
           ((null reply)
            (message "helia sync: the replica is not answering; saving normally")
            nil)
           ((eq (alist-get 'ok reply) t)
            (let ((merged (alist-get 'text reply)))
              (unless (string= merged text)
                (helia-sync--replace merged))
              (helia-sync--settle merged)
              t))
           (t
            (message "helia sync: %s; saving normally" (alist-get 'error reply))
            (helia-sync-mode -1)
            nil)))))))

(defun helia-sync--write-contents ()
  "Save through the replica (for `write-contents-functions')."
  (helia-sync-push))

(defun helia-sync--after-change (&rest _)
  (when helia-sync--timer (cancel-timer helia-sync--timer))
  (let ((buf (current-buffer)))
    (setq helia-sync--timer
          (run-with-idle-timer
           helia-sync-idle nil
           (lambda ()
             (when (buffer-live-p buf)
               (with-current-buffer buf
                 (setq helia-sync--timer nil)
                 (helia-sync-push))))))))

(defun helia-sync--check-buffer ()
  "Take in a change the replica wrote to this buffer's file."
  (when (and helia-sync-mode buffer-file-name (not helia-sync--busy)
             (not (verify-visited-file-modtime (current-buffer))))
    (if (not (file-exists-p buffer-file-name))
        (progn
          (message "helia sync: %s was removed or moved on another device"
                   (file-name-nondirectory buffer-file-name))
          (helia-sync-mode -1))
      (let ((disk (helia-sync--read buffer-file-name)))
        (cond
         ((string= disk helia-sync--base) (set-visited-file-modtime))
         ((string= (helia-sync--text) helia-sync--base)
          (helia-sync--replace disk)
          (helia-sync--settle disk))
         ;; Unsent typing: the replica merges it with what changed.
         (t (helia-sync-push)))))))

(defun helia-sync--poll ()
  (dolist (buf (buffer-list))
    (when (buffer-local-value 'helia-sync-mode buf)
      (with-current-buffer buf
        (condition-case err
            (helia-sync--check-buffer)
          (error (message "helia sync: %s" (error-message-string err))))))))

;;;###autoload
(define-minor-mode helia-sync-mode
  "Edit this file live with the other devices of a synced tree."
  :lighter " Sync"
  (if helia-sync-mode
      (let ((root (and buffer-file-name (helia-sync--find-root buffer-file-name))))
        (if (not root)
            (progn (setq helia-sync-mode nil)
                   (message "helia sync: not in a synced tree"))
          (setq helia-sync--root root)
          (setq helia-sync--base (helia-sync--read buffer-file-name))
          (when (bound-and-true-p auto-revert-mode) (auto-revert-mode -1))
          (add-hook 'after-change-functions #'helia-sync--after-change nil t)
          (add-hook 'write-contents-functions #'helia-sync--write-contents nil t)
          (unless helia-sync--poll-timer
            (setq helia-sync--poll-timer
                  (run-with-timer helia-sync-poll helia-sync-poll #'helia-sync--poll)))))
    (remove-hook 'after-change-functions #'helia-sync--after-change t)
    (remove-hook 'write-contents-functions #'helia-sync--write-contents t)
    (when helia-sync--timer (cancel-timer helia-sync--timer))
    (setq helia-sync--timer nil helia-sync--base nil)))

;;;###autoload
(defun helia-sync-maybe-enable ()
  "Turn on `helia-sync-mode' when the visited file is in a synced tree."
  (when (and buffer-file-name (helia-sync--find-root buffer-file-name))
    (helia-sync-mode 1)))

(provide 'helia-sync)
;;; helia-sync.el ends here
