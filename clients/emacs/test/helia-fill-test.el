;;; helia-fill-test.el --- Tests for helia-fill.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-fill-test.el \
;;     -f ert-run-tests-batch-and-exit
;;
;; The tree-sitter tests need typst-ts-mode on `load-path' and the typst
;; grammar on `treesit-extra-load-path'; they are skipped otherwise.

;;; Code:

(require 'ert)
(require 'helia)

(defun helia-fill-test--treesit-p ()
  (and (eq (get 'helia-mode 'derived-mode-parent) 'typst-ts-mode)
       (treesit-ready-p 'typst t)))

(defun helia-fill-test--type (text &optional width)
  "Type TEXT at the end of the buffer with `auto-fill-mode' on at WIDTH."
  (setq fill-column (or width 30))
  (auto-fill-mode 1)
  (goto-char (point-max))
  (dolist (c (string-to-list text))
    (let ((last-command-event c))
      (call-interactively #'self-insert-command))))

(defmacro helia-fill-test--in (contents &rest body)
  "BODY in a `helia-mode' buffer holding CONTENTS, without `helia fmt':
these test the fallback filler and auto-fill."
  (declare (indent 1))
  `(let ((helia-executable "/nonexistent/helia"))
     (with-temp-buffer
       (insert ,contents)
       (helia-mode)
       ,@body)))

(defconst helia-fill-test--fake-fmt
  "#!/bin/sh
# fake helia: record the arguments, upcase stdin
echo \"$@\" > \"$(dirname \"$0\")/args\"
tr a-z A-Z
"
  "A fake `helia' for the M-q plumbing.")

(defmacro helia-fill-test--with-fake (dir &rest body)
  "BODY with `helia-executable' a fake recording its arguments in DIR/args."
  (declare (indent 1))
  `(let* ((,dir (file-name-as-directory (make-temp-file "helia-fmt" t)))
          (helia-executable (expand-file-name "helia" ,dir)))
     (unwind-protect
         (progn
           (with-temp-file helia-executable (insert helia-fill-test--fake-fmt))
           (set-file-modes helia-executable #o755)
           ,@body)
       (delete-directory ,dir t))))

(ert-deftest helia-fill-test-auto-fill-prose ()
  (helia-fill-test--in ""
    (helia-fill-test--type "Some prose here that keeps going well past the fill column okay ")
    (should (equal (buffer-string)
                   "Some prose here that keeps\ngoing well past the fill\ncolumn okay "))))

(ert-deftest helia-fill-test-auto-fill-content-block ()
  (skip-unless (helia-fill-test--treesit-p))
  (helia-fill-test--in "#definition["
    (helia-fill-test--type "Prose inside a content block wraps too ")
    (should (string-match-p "\n" (buffer-string)))))

(ert-deftest helia-fill-test-auto-fill-leaves-meta-alone ()
  (skip-unless (helia-fill-test--treesit-p))
  (helia-fill-test--in "#helia.meta(title: \""
    (helia-fill-test--type "a rather long title that goes past the column\") ")
    ;; A break after the closing paren is back in prose, and allowed.
    (should (string-prefix-p "#helia.meta(title: \"a rather long title that goes past the column\")"
                             (buffer-string)))))

(ert-deftest helia-fill-test-no-break-in-raw-span ()
  (skip-unless (helia-fill-test--treesit-p))
  (helia-fill-test--in "Some text with `a raw span that is long` then more words after it.\n"
    (setq fill-column 30)
    (goto-char (point-min))
    (fill-paragraph)
    (should (string-match-p "`a raw span that is long`" (buffer-string)))))

(ert-deftest helia-fill-test-fill-paragraph-in-meta-is-noop ()
  (skip-unless (helia-fill-test--treesit-p))
  (let ((src "#helia.meta(\n  title: \"T\",\n  tags: (\"a\", \"b\"),\n)\n"))
    (helia-fill-test--in src
      (goto-char (point-min))
      (search-forward "tags")
      (fill-paragraph)
      (should (equal (buffer-string) src)))))

(ert-deftest helia-fill-test-paragraph-after-meta ()
  (helia-fill-test--in "#helia.meta(\n  title: \"T\",\n)\nOne line\nand another.\n"
    (setq fill-column 70)
    (goto-char (point-max))
    (forward-line -1)
    (fill-paragraph)
    (should (equal (buffer-string)
                   "#helia.meta(\n  title: \"T\",\n)\nOne line and another.\n"))))

(ert-deftest helia-fill-test-heading-not-joined ()
  (helia-fill-test--in "= A heading\nFirst line\nsecond line.\n"
    (setq fill-column 70)
    (goto-char (point-max))
    (forward-line -1)
    (fill-paragraph)
    (should (equal (buffer-string) "= A heading\nFirst line second line.\n"))))

(ert-deftest helia-fill-test-auto-fill-moves-math-whole ()
  (helia-fill-test--in ""
    (helia-fill-test--type "Some prose then $a + b + c + d$ more ")
    (should (equal (buffer-string) "Some prose then\n$a + b + c + d$ more "))))

(ert-deftest helia-fill-test-auto-fill-no-list-marker ()
  (helia-fill-test--in ""
    (helia-fill-test--type "Some words here, x - y more ")
    (should-not (string-match-p "^- " (buffer-string)))))

(ert-deftest helia-fill-test-m-q-runs-helia-fmt ()
  (helia-fill-test--with-fake dir
    (with-temp-buffer
      (insert "first\nsecond line\nthird\n")
      (helia-mode)
      (goto-char (point-min))
      (forward-line 1)
      (forward-char 3)
      (helia-fill-paragraph)
      (should (equal (buffer-string) "FIRST\nSECOND LINE\nTHIRD\n"))
      (should (equal (with-temp-buffer
                       (insert-file-contents (expand-file-name "args" dir))
                       (string-trim (buffer-string)))
                     (format "fmt --stdin --width %d --lines 2:2" helia-fmt-width))))))

(ert-deftest helia-fill-test-format-on-save ()
  (helia-fill-test--with-fake dir
    (let ((file (expand-file-name "e.hel" dir)))
      (with-current-buffer (find-file-noselect file)
        (insert "text\n")
        (let ((helia-fmt-on-save nil)) (save-buffer))
        (should (equal (buffer-string) "text\n"))
        (insert "more\n")
        (let ((helia-fmt-on-save t)) (save-buffer))
        (should (equal (buffer-string) "TEXT\nMORE\n"))
        (should (equal (with-temp-buffer (insert-file-contents file) (buffer-string))
                       "TEXT\nMORE\n"))
        (kill-buffer)))))

(ert-deftest helia-fill-test-real-helia-fmt ()
  "With HELIA_FMT_TEST_BIN, M-q through a real `helia fmt'."
  (let ((bin (getenv "HELIA_FMT_TEST_BIN")))
    (skip-unless (and bin (file-executable-p bin)))
    (let ((helia-executable bin))
      (with-temp-buffer
        (insert "#helia.meta( title: [T], date: \"x\")\n\nA fairly long sentence that "
                "has an inline formula $f : A -> B$ near the end of it.\nNext.\n\nOther\npara.\n")
        (helia-mode)
        (goto-char (point-min))
        (search-forward "fairly")
        (setq fill-column 60)
        (helia-fill-paragraph)
        (should (equal (buffer-string)
                       (concat "#helia.meta( title: [T], date: \"x\")\n\n"
                               "A fairly long sentence that has an inline formula\n"
                               "$f : A -> B$ near the end of it. Next.\n\nOther\npara.\n")))
        (goto-char (point-min))
        (helia-fill-paragraph)
        (should (string-prefix-p "#helia.meta(\n  title: [T],\n  date: \"x\",\n)\n"
                                 (buffer-string)))))))

(ert-deftest helia-fill-test-context ()
  ;; `|' marks the position asked about; the buffer is otherwise unfinished,
  ;; as it is while typing.
  (dolist (case '(("Plain prose |" markup)
                  ("#helia.meta(title: \"a rather |" string)
                  ("#helia.meta(\n  tags: (\"a\", |" paren)
                  ("#helia.meta(title: [A long |" content)
                  ("#definition[Prose inside |" content)
                  ("#definition[x] then prose |" markup)
                  ("#link(\"https://a.b\")[text] and |" markup)
                  ("#let x = 1 + |" line)
                  ("#let x = 1\nProse |" markup)
                  ("Text with `raw |" raw)
                  ("```agda\nf x = |" raw)
                  ("```agda\nf x\n```\nAfter |" markup)
                  ("Math $x + |" math)
                  ("See https://example.org and |" markup)
                  ("// a comment |" comment)
                  ("#{\n  let y = |" brace)
                  ("Escaped \\#helia.meta( |" markup)))
    (with-temp-buffer
      (insert (car case))
      (search-backward "|")
      (delete-char 1)
      (should (equal (list (car case) (helia-fill--context (point)))
                     (list (car case) (cadr case)))))))

(ert-deftest helia-fill-test-auto-fill-stops-in-code ()
  (helia-fill-test--in "#helia.meta(title: \""
    (helia-fill-test--type "a rather long title that goes past the column\") ")
    ;; A break after the closing paren is back in prose, and allowed.
    (should (string-prefix-p "#helia.meta(title: \"a rather long title that goes past the column\")"
                             (buffer-string)))))

(ert-deftest helia-fill-test-auto-fill-heading ()
  (helia-fill-test--in "= "
    (helia-fill-test--type "A heading long enough to pass the fill column ")
    (should-not (string-match-p "\n" (buffer-string)))))

(ert-deftest helia-fill-test-auto-fill-on-by-default ()
  (helia-fill-test--in ""
    (should (eq auto-fill-function #'helia-fill-auto-fill-function))))

(ert-deftest helia-fill-test-m-q-binding ()
  (should (eq (lookup-key helia-mode-map (kbd "M-q")) #'helia-fill-paragraph)))

(provide 'helia-fill-test)

;;; helia-fill-test.el ends here
