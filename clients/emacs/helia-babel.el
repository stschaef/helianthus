;;; helia-babel.el --- Show evaluated chunk results inline -*- lexical-binding: t; -*-

;; Chunks declared with `#chunk(eval: true, ..)' (@base/literate) run at
;; build time, org-babel style (docs/manual/literate.md, "Evaluating
;; chunks").  `helia-babel-eval' (C-c C-v C-e) sends the buffer to the daemon
;; (`entry.source.set' when modified), asks for the result of the chunk at
;; point (`chunk.eval') and shows it in an overlay after the chunk;
;; `helia-babel-clear' (C-c C-v C-k) removes the overlays.  Results are cached
;; by program, like in a build, so re-evaluating an unchanged chunk is
;; instant.

;;; Code:

(require 'helia)

(defface helia-babel-result
  '((t :inherit shadow :extend t))
  "Face of inline chunk results."
  :group 'helia)

(defface helia-babel-error
  '((t :inherit error :extend t))
  "Face of failed chunk results."
  :group 'helia)

(defvar-local helia-babel--overlays nil "Result overlays of this buffer.")

(defun helia-babel--entry-id ()
  "Entry ID of this buffer's file."
  (or (and buffer-file-name (file-name-base buffer-file-name))
      (user-error "Buffer is not visiting a helia entry")))

(defun helia-babel--format (r)
  "The overlay text for `chunk.eval' result R."
  (let ((status (plist-get r :status))
        (text (or (plist-get r :text) "")))
    (cond
     ((not (eq (plist-get r :found) t)) nil)
     ((not (eq (plist-get r :evaluated) t)) "  (not evaluated: add `eval: true')")
     ((equal status "pending") "  (runs in the second pass: build to see the result)")
     (t (propertize
         (concat "\n" (mapconcat (lambda (l) (concat "  ⇒ " l)) (split-string text "\n") "\n"))
         'face (if (equal status "error") 'helia-babel-error 'helia-babel-result))))))

(defun helia-babel--show (line text)
  "Show TEXT after LINE (1-based) of the buffer, replacing an overlay there."
  (save-excursion
    (goto-char (point-min))
    (forward-line (1- line))
    (let ((eol (line-end-position)))
      (setq helia-babel--overlays
            (seq-remove (lambda (o)
                          (when (or (null (overlay-start o)) (= (overlay-start o) eol))
                            (delete-overlay o)
                            t))
                        helia-babel--overlays))
      (let ((o (make-overlay eol eol nil t nil)))
        (overlay-put o 'helia-babel t)
        (overlay-put o 'after-string text)
        (push o helia-babel--overlays)
        o))))

(defun helia-babel-eval ()
  "Show the result of the evaluated chunk at point in an overlay."
  (interactive)
  (let* ((root (helia-root-or-error))
         (id (helia-babel--entry-id))
         (line (line-number-at-pos)))
    (when (buffer-modified-p)
      (helia--rpc root "entry.source.set"
               (list :id id :text (buffer-substring-no-properties (point-min) (point-max)))))
    (let* ((r (helia--rpc root "chunk.eval" (list :id id :line line)))
           (text (helia-babel--format r)))
      (if (not text)
          (user-error "No chunk at point")
        (helia-babel--show (plist-get r :end_line) text)
        (message "helia: %s" (or (plist-get r :name) "chunk"))))))

(defun helia-babel-clear ()
  "Remove the chunk result overlays of this buffer."
  (interactive)
  (mapc #'delete-overlay helia-babel--overlays)
  (setq helia-babel--overlays nil))

(define-key helia-mode-map (kbd "C-c C-v C-e") #'helia-babel-eval)
(define-key helia-mode-map (kbd "C-c C-v C-k") #'helia-babel-clear)

(provide 'helia-babel)

;;; helia-babel.el ends here
