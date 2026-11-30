;;; helia-edits.el --- Apply widget edits (helia-edits.json) from Emacs -*- lexical-binding: t; -*-

;; Widgets on a statically built helia site cannot write to the project; they
;; queue edits in the browser's edit outbox, which downloads them as
;; `helia-edits.json'.  `helia-apply-edits' applies such a file with `helia apply'
;; (through a running daemon when there is one), showing the report.
;; See docs/manual/widgets.md, "Persistent data".

;;; Code:

(require 'helia)

(defcustom helia-edits-default-file "~/Downloads/helia-edits.json"
  "Default file offered by `helia-apply-edits'."
  :type 'file
  :group 'helia)

(defun helia-edits--command (file force dry-run)
  "The `helia apply' argument list for FILE with FORCE and DRY-RUN."
  (append (list "apply" (expand-file-name file))
          (when force '("--force"))
          (when dry-run '("--dry-run"))))

;;;###autoload
(defun helia-apply-edits (file &optional force dry-run)
  "Apply the widget edits in FILE (a helia-edits.json) to the current project.
With one prefix argument, FORCE: apply over conflicts (fields that
changed since the page was built).  With two, DRY-RUN: only report.
Returns the exit code of `helia apply' (0 when everything was applied)."
  (interactive
   (list (read-file-name "Apply edits from: "
                         (file-name-directory (expand-file-name helia-edits-default-file))
                         nil t
                         (file-name-nondirectory helia-edits-default-file))
         (equal current-prefix-arg '(4))
         (equal current-prefix-arg '(16))))
  (let* ((root (helia-root-or-error))
         (default-directory (file-name-as-directory root))
         (buf (get-buffer-create "*helia edits*"))
         (code (with-current-buffer buf
                 (let ((inhibit-read-only t))
                   (erase-buffer)
                   (apply #'call-process helia-executable nil t nil
                          (helia-edits--command file force dry-run))))))
    (with-current-buffer buf
      (special-mode)
      (goto-char (point-min)))
    (if (and (integerp code) (= code 0))
        (message "helia apply: %s"
                 (with-current-buffer buf
                   (string-trim (car (last (split-string (buffer-string) "\n" t))))))
      (display-buffer buf)
      (message "helia apply failed (exit %s); see *helia edits*" code))
    ;; Refresh visited entries that the edits rewrote.
    (dolist (b (buffer-list))
      (with-current-buffer b
        (when (and buffer-file-name (not (buffer-modified-p))
                   (string-prefix-p (expand-file-name root) buffer-file-name)
                   (not (verify-visited-file-modtime b)))
          (revert-buffer t t t))))
    code))

(provide 'helia-edits)
;;; helia-edits.el ends here
