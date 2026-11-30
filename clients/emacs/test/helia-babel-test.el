;;; helia-babel-test.el --- Tests for helia-babel.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-babel-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; `helia-babel-eval' against a stubbed transport: the unsaved buffer is sent
;; first, `chunk.eval' gets the entry and line, the result overlay lands
;; after the chunk's last code line (replacing an older one), errors and
;; pending results are shown as such, and `helia-babel-clear' removes them.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia)

(defmacro helia-babel-test--with (reply &rest body)
  "Run BODY in a helia buffer whose daemon answers `chunk.eval' with REPLY."
  (declare (indent 1))
  `(let ((calls nil)
         (dir (make-temp-file "helia-babel" t)))
     (unwind-protect
         (with-temp-buffer
           (write-region "" nil (expand-file-name "helia.toml" dir))
           (setq buffer-file-name (expand-file-name "bb-0001.hel" dir)
                 default-directory (file-name-as-directory dir))
           (helia-mode)
           (insert "#chunk(eval: true)[```sh\necho hi\necho there\n```]\nAfter.\n")
           (cl-letf (((symbol-function 'helia--rpc)
                      (lambda (_root method params)
                        (push (cons method params) calls)
                        (when (equal method "chunk.eval") ,reply))))
             ,@body))
       (delete-directory dir t))))

(defun helia-babel-test--after-strings ()
  (delq nil (mapcar (lambda (o) (overlay-get o 'after-string)) helia-babel--overlays)))

(ert-deftest helia-babel-shows-result-after-chunk ()
  (helia-babel-test--with
      (list :id "bb-0001" :anchor "chunk-bb-0001-1" :name "" :found t :evaluated t
            :status "ok" :results "output" :text "hi\nthere" :end_line 3)
    (goto-char (point-min))
    (forward-line 1)
    (set-buffer-modified-p t)
    (helia-babel-eval)
    (should (equal (car (car (last calls))) "entry.source.set"))
    (should (equal (plist-get (cdr (car (last calls))) :id) "bb-0001"))
    (let ((ev (cdr (assoc "chunk.eval" calls))))
      (should (equal (plist-get ev :line) 2)))
    (let ((o (car helia-babel--overlays)))
      (should (= (overlay-start o) (save-excursion (goto-char (point-min)) (forward-line 2) (line-end-position))))
      (should (string-match-p "⇒ hi\n  ⇒ there" (overlay-get o 'after-string)))
      (should (eq (get-text-property 1 'face (overlay-get o 'after-string)) 'helia-babel-result)))
    ;; Re-evaluating replaces the overlay.
    (helia-babel-eval)
    (should (= (length helia-babel--overlays) 1))
    (helia-babel-clear)
    (should (null helia-babel--overlays))))

(ert-deftest helia-babel-error-pending-and-missing ()
  (helia-babel-test--with
      (list :found t :evaluated t :status "error" :text "boom" :end_line 3)
    (set-buffer-modified-p nil)
    (helia-babel-eval)
    (should-not (assoc "entry.source.set" calls))
    (should (eq (get-text-property 1 'face (car (helia-babel-test--after-strings))) 'helia-babel-error)))
  (helia-babel-test--with (list :found t :evaluated t :status "pending" :text "" :end_line 3)
    (helia-babel-eval)
    (should (string-match-p "second pass" (car (helia-babel-test--after-strings)))))
  (helia-babel-test--with (list :found :json-false :evaluated :json-false :end_line 0)
    (should-error (helia-babel-eval) :type 'user-error)))

(ert-deftest helia-babel-keys ()
  (should (eq (lookup-key helia-mode-map (kbd "C-c C-v C-e")) #'helia-babel-eval))
  (should (eq (lookup-key helia-mode-map (kbd "C-c C-v C-k")) #'helia-babel-clear)))

;;; helia-babel-test.el ends here
