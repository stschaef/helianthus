;;; helia-bullets-test.el --- Tests for helia-bullets.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-bullets-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: bullet glyph selection per heading level, that the buffer text
;; itself is never modified, `helia-bullets-outline-level' on headings and
;; transclusion lines, that folding hides body text and that TAB cycling
;; toggles it, and that toggling `helia-bullets-mode' off removes every
;; decoration it installed.

;;; Code:

(require 'ert)
(require 'outline)
(require 'helia-bullets)

;;; Helpers

(defmacro helia-bullets-test--with-buffer (content &rest body)
  "Insert CONTENT into a temp buffer, enable `helia-bullets-mode', run BODY."
  (declare (indent 1))
  `(with-temp-buffer
     (insert ,content)
     (helia-bullets-mode 1)
     (font-lock-ensure)
     ,@body))

(defun helia-bullets-test--glyph-text (pos)
  "Return the text of the `display' glyph at POS, or nil."
  (let ((disp (get-text-property pos 'display)))
    (and disp (substring-no-properties disp))))

;;; Bullet glyphs per level

(ert-deftest helia-bullets-test-glyph-per-level ()
  (helia-bullets-test--with-buffer "= One\n== Two\n=== Three\n"
    (goto-char (point-min))
    (should (equal (helia-bullets-test--glyph-text (point)) (nth 0 helia-bullets-list)))
    (should (eq (get-text-property 0 'face (get-text-property (point) 'display))
                'helia-bullets-face))
    (forward-line 1)
    (should (equal (helia-bullets-test--glyph-text (point)) (nth 1 helia-bullets-list)))
    (forward-line 1)
    (should (equal (helia-bullets-test--glyph-text (point)) (nth 2 helia-bullets-list)))))

(ert-deftest helia-bullets-test-glyph-cycles-past-list-length ()
  (let ((helia-bullets-list '("A" "B")))
    (helia-bullets-test--with-buffer "= One\n== Two\n=== Three\n==== Four\n"
      (goto-char (point-min))
      (should (equal (helia-bullets-test--glyph-text (point)) "A"))
      (forward-line 1)
      (should (equal (helia-bullets-test--glyph-text (point)) "B"))
      (forward-line 1)
      (should (equal (helia-bullets-test--glyph-text (point)) "A"))
      (forward-line 1)
      (should (equal (helia-bullets-test--glyph-text (point)) "B")))))

(ert-deftest helia-bullets-test-no-hide-when-configured-off ()
  (let ((helia-hide-heading-markers nil))
    (helia-bullets-test--with-buffer "= One\n"
      (goto-char (point-min))
      (should (null (get-text-property (point) 'display)))
      ;; The level is still recorded even when not hidden.
      (should (= (get-text-property (point) 'helia-bullets-level) 1)))))

;;; Buffer text is never modified

(ert-deftest helia-bullets-test-buffer-text-unchanged ()
  (let ((content "= Heading\nsome body text\n== Sub heading\nmore text\n"))
    (helia-bullets-test--with-buffer content
      (should (equal (buffer-string) content)))))

;;; outline-level

(ert-deftest helia-bullets-test-outline-level-headings ()
  (helia-bullets-test--with-buffer "= One\n== Two\n=== Three\nplain text\n"
    (goto-char (point-min))
    (should (= (helia-bullets-outline-level) 1))
    (forward-line 1)
    (should (= (helia-bullets-outline-level) 2))
    (forward-line 1)
    (should (= (helia-bullets-outline-level) 3))))

(ert-deftest helia-bullets-test-outline-level-transclusion-nests-deep ()
  (helia-bullets-test--with-buffer "= One\n#helia.transclude(\"x\")\n"
    (goto-char (point-min))
    (forward-line 1)
    (should (> (helia-bullets-outline-level) 3))))

;; The deprecated `#forest.transclude' spelling is still a transclusion.
(ert-deftest helia-bullets-test-outline-level-legacy-transclusion ()
  (helia-bullets-test--with-buffer "= One\n#forest.transclude(\"x\")\n"
    (goto-char (point-min))
    (forward-line 1)
    (should (> (helia-bullets-outline-level) 3))))

;;; Folding hides body text, and cycling toggles it

(ert-deftest helia-bullets-test-folding-hides-body ()
  (helia-bullets-test--with-buffer "= One\nbody one\n== Two\nbody two\n"
    (goto-char (point-min))
    (outline-hide-subtree)
    (save-excursion
      (forward-line 1)
      (should (outline-invisible-p (point))))))

(ert-deftest helia-bullets-test-tab-cycle-toggles ()
  (helia-bullets-test--with-buffer "= One\nbody one\n"
    (goto-char (point-min))
    (helia-bullets-tab-cycle)
    (let ((after-first (save-excursion (forward-line 1) (outline-invisible-p (point)))))
      (goto-char (point-min))
      (helia-bullets-tab-cycle)
      (let ((after-second (save-excursion (forward-line 1) (outline-invisible-p (point)))))
        (should (not (eq (and after-first t) (and after-second t))))))))

(ert-deftest helia-bullets-test-tab-off-heading-falls-back ()
  (helia-bullets-test--with-buffer "= One\nbody one\n"
    (goto-char (point-max))
    ;; Off a heading line, TAB should not error and should not be treated
    ;; as a fold-cycle (it should fall through to indentation).
    (should-not (helia-bullets--on-heading-p))))

;;; Promoting and demoting

(ert-deftest helia-bullets-test-demote-and-promote-heading ()
  (helia-bullets-test--with-buffer "= A\n== B <b>\ntext\n=== C\n= D\n"
    (goto-char (point-min))
    (forward-line 1)
    (helia-bullets-demote)
    (should (equal (buffer-string) "= A\n=== B <b>\ntext\n=== C\n= D\n"))
    (helia-bullets-promote)
    (helia-bullets-promote)
    (should (equal (buffer-string) "= A\n= B <b>\ntext\n=== C\n= D\n"))
    (should-error (helia-bullets-promote) :type 'user-error)
    (forward-line 1)
    (should-error (helia-bullets-demote) :type 'user-error)))

(ert-deftest helia-bullets-test-subtree-moves-with-its-heading ()
  (helia-bullets-test--with-buffer "= A\n== B\ntext\n=== C\n== E\n= D\n"
    (goto-char (point-min))
    (forward-line 1)
    (helia-bullets-demote-subtree)
    (should (equal (buffer-string) "= A\n=== B\ntext\n==== C\n== E\n= D\n"))
    (helia-bullets-promote-subtree)
    (helia-bullets-promote-subtree)
    (should (equal (buffer-string) "= A\n= B\ntext\n== C\n== E\n= D\n"))
    ;; A sub-heading that would pass the top level stops the whole move.
    (goto-char (point-min))
    (should-error (helia-bullets-promote-subtree) :type 'user-error)
    (should (equal (buffer-string) "= A\n= B\ntext\n== C\n== E\n= D\n"))))

(ert-deftest helia-bullets-test-level-keys-only-on-headings ()
  (helia-bullets-test--with-buffer "= A\ntext\n"
    (goto-char (point-min))
    (should (eq (key-binding (kbd "M-<right>")) #'helia-bullets-demote))
    (forward-line 1)
    (should-not (eq (key-binding (kbd "M-<right>")) #'helia-bullets-demote))))

;;; Evil

(ert-deftest helia-bullets-test-evil-normal-state-tab-cycles ()
  ;; Evil's normal state binds TAB to `evil-jump-forward' above minor-mode
  ;; maps; the mode binds the cycling keys in that state too.
  (skip-unless (require 'evil nil t))
  (helia-bullets-test--with-buffer "= One\nbody one\n"
    (evil-local-mode 1)
    (evil-normal-state)
    (should (eq (key-binding (kbd "TAB")) #'helia-bullets-tab-cycle))
    (should (eq (key-binding (kbd "<backtab>")) #'helia-bullets-shifttab-cycle))))

;;; Toggling the minor mode removes decorations

(ert-deftest helia-bullets-test-toggle-off-removes-decorations ()
  (helia-bullets-test--with-buffer "= One\n== Two\n"
    (goto-char (point-min))
    (should (get-text-property (point) 'display))
    (helia-bullets-mode -1)
    (should (null (get-text-property (point-min) 'display)))
    (should (null (get-text-property (point-min) 'helia-bullets-level)))
    (should-not (bound-and-true-p helia-bullets-mode))))

(ert-deftest helia-bullets-test-toggle-off-then-on-again ()
  (helia-bullets-test--with-buffer "= One\n"
    (helia-bullets-mode -1)
    (helia-bullets-mode 1)
    (font-lock-ensure)
    (goto-char (point-min))
    (should (get-text-property (point) 'display))))

(provide 'helia-bullets-test)

;;; helia-bullets-test.el ends here
