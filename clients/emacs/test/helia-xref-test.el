;;; helia-xref-test.el --- Tests for helia-xref.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-xref-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: what is at point (`@id', `@id:label', local labels, strings of
;; `#import'/`helia.link'/`helia.transclude', identifiers), `#import'
;; parsing, and going to definitions in a small project on disk (entries,
;; labels, local `#let's, names imported explicitly, with `as', by `*' and
;; transitively), plus the fallback from another xref backend and the
;; `entry.get' source buffer of an entry without a file.  No daemon runs:
;; entry files are found under the project root.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia)

(defconst helia-xref-test--files
  '(("helia.toml" . "")
    ("entries/macros.hel" . "#import \"deep\": *\n#let foo(x) = x\n#let (a, bee) = (1, 2)\n\n= Section <sec>\n")
    ("entries/deep.hel" . "// deep\n#let deepname = 1\n")
    ("entries/star.hel" . "#import \"deep\": *\n#let starred = 2\n")
    ("entries/note.hel" . "#import \"macros\": foo, bee as b2\n#import \"star\": *\n#let local-thing = 1\n\nA paragraph <here>.\nSee @macros and @macros:sec, @here and @:here, me@example.org.\n#local-thing #foo(1) #b2 #deepname #starred #nothing\n#helia.link(\"macros:sec\") #helia.transclude(\"macros\") #helia.link(\"<macros:sec>\")\n"))
  "The test project: relative path to contents.")

(defmacro helia-xref-test--with-project (&rest body)
  "Run BODY visiting note.hel of a fresh test project, with no daemon."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "helia-xref-test-" t)))
          (auto-mode-alist nil))
     (unwind-protect
         (progn
           (dolist (f helia-xref-test--files)
             (let ((path (expand-file-name (car f) root)))
               (make-directory (file-name-directory path) t)
               (with-temp-file path (insert (cdr f)))))
           (cl-letf (((symbol-function 'helia-daemon-reachable-p) #'ignore))
             (with-current-buffer (find-file-noselect (expand-file-name "entries/note.hel" root))
               (setq-local xref-backend-functions (list (lambda () 'helia)))
               ,@body)))
       (dolist (b (buffer-list))
         (when (and (buffer-file-name b) (string-prefix-p root (buffer-file-name b)))
           (with-current-buffer b (set-buffer-modified-p nil))
           (kill-buffer b)))
       (delete-directory root t))))

(defun helia-xref-test--at (needle &optional offset)
  "Move point OFFSET (default 1) characters into the first NEEDLE."
  (goto-char (point-min))
  (should (search-forward needle nil t))
  (goto-char (+ (match-beginning 0) (or offset 1))))

(defun helia-xref-test--jump (needle &optional offset)
  "Go to the definition of what is OFFSET into NEEDLE.
Return (FILE-NAME . TEXT-FROM-POINT-TO-EOL) of where it lands."
  (save-window-excursion
    (let ((origin (current-buffer)))
      (switch-to-buffer origin)
      (helia-xref-test--at needle offset)
      (helia-goto-definition)
      (prog1 (cons (if (buffer-file-name) (file-name-nondirectory (buffer-file-name)) (buffer-name))
                   (buffer-substring-no-properties (point) (line-end-position)))
        (switch-to-buffer origin)))))

;;; What is at point

(ert-deftest helia-xref-test-ref-at-point ()
  (helia-xref-test--with-project
    (cl-flet ((at (needle &optional offset)
                (helia-xref-test--at needle offset)
                (helia--ref-at-point)))
      (should (equal (at "@macros ") '(entry "macros" nil)))
      (should (equal (at "@macros " 0) '(entry "macros" nil)))
      (should (equal (at "@macros:sec" 9) '(entry "macros" "sec")))
      ;; `@here' is a label of this entry; trailing punctuation is dropped.
      (should (equal (at "@here") '(label "here")))
      (should (equal (at "@:here") '(label "here")))
      ;; An e-mail address is not a reference.
      (should (equal (at "me@example" 4) '(ident "example")))
      (should (equal (at "\"macros\": foo" 2) '(entry "macros" nil)))
      (should (equal (at "foo, bee") '(ident "foo")))
      (should (equal (at "#local-thing" 3) '(ident "local-thing")))
      (should (equal (at "#local-thing" 0) '(ident "local-thing")))
      (should (equal (at "link(\"macros:sec\")" 7) '(link "macros:sec")))
      (should (equal (at "transclude(\"macros\")" 13) '(link "macros"))))))

(ert-deftest helia-xref-test-imports ()
  (with-temp-buffer
    (insert "#import \"a\": x, y as z // c\n#import \"@base/b\": *\n#import \"c\": (\n  p,\n  q as r,\n)\n")
    (should (equal (helia--imports)
                   '(("a" ("x" . "x") ("z" . "y"))
                     ("@base/b" . *)
                     ("c" ("p" . "p") ("r" . "q")))))))

(ert-deftest helia-xref-test-exports ()
  (with-temp-buffer
    (insert "#import \"a\": x\n#export(\"m\", \"lto\", \"with\")\n#export(\"n\")\n")
    (should (equal (helia--imports)
                   '(("a" ("x" . "x"))
                     ("m" ("lto" . "lto") ("with" . "with"))
                     ("n" . *))))))

(ert-deftest helia-xref-test-let-regexp ()
  (dolist (case '(("#let foo(x) = x" . t) ("#let foo = 1" . t) ("  #let foo" . t)
                  ("#let (a, foo) = (1, 2)" . t) ("#let (foo,b) = x" . t)
                  ("#let foobar = 1" . nil) ("#let foo-bar = 1" . nil) ("let foo = 1" . nil)))
    (should (eq (and (string-match-p (helia--let-regexp "foo") (car case)) t) (cdr case)))))

;;; Going to definitions

(ert-deftest helia-xref-test-entries-and-labels ()
  (helia-xref-test--with-project
    (goto-char (point-max))
    (insert "@nowhere-entry\n")
    (should (equal (helia-xref-test--jump "@macros ") '("macros.hel" . "#import \"deep\": *")))
    (should (equal (helia-xref-test--jump "@macros:sec" 9) '("macros.hel" . "<sec>")))
    (should (equal (helia-xref-test--jump "@here") '("note.hel" . "<here>.")))
    (should (equal (helia-xref-test--jump "@:here") '("note.hel" . "<here>.")))
    (should (equal (helia-xref-test--jump "\"star\"" 2) '("star.hel" . "#import \"deep\": *")))
    (should (equal (helia-xref-test--jump "link(\"macros:sec\")" 7) '("macros.hel" . "<sec>")))
    (should (equal (helia-xref-test--jump "link(\"<macros:sec>\")" 7) '("macros.hel" . "<sec>")))
    (should (equal (helia-xref-test--jump "transclude(\"macros\")" 13)
                   '("macros.hel" . "#import \"deep\": *")))
    (should-error (helia-xref-test--jump "@nowhere-entry") :type 'user-error)))

(ert-deftest helia-xref-test-definitions ()
  (helia-xref-test--with-project
    ;; Local, explicit import, `as', destructuring, `*' and transitive `*'.
    (should (equal (helia-xref-test--jump "#local-thing #" 3) '("note.hel" . "local-thing = 1")))
    (should (equal (helia-xref-test--jump "#foo(1)" 2) '("macros.hel" . "foo(x) = x")))
    (should (equal (helia-xref-test--jump "foo, bee") '("macros.hel" . "foo(x) = x")))
    (should (equal (helia-xref-test--jump "#b2" 2) '("macros.hel" . "bee) = (1, 2)")))
    (should (equal (helia-xref-test--jump "#starred" 2) '("star.hel" . "starred = 2")))
    (should (equal (helia-xref-test--jump "#deepname" 2) '("deep.hel" . "deepname = 1")))
    ;; A builtin, or anything else not bound by a `#let'.
    (should-error (helia-xref-test--jump "#nothing" 2) :type 'user-error)))

(ert-deftest helia-xref-test-unsaved-edits-count ()
  (helia-xref-test--with-project
    (with-current-buffer (find-file-noselect (expand-file-name "entries/deep.hel" root))
      (goto-char (point-min))
      (insert "\n\n"))
    (should (equal (helia-xref-test--jump "#deepname" 2) '("deep.hel" . "deepname = 1")))
    (with-current-buffer (get-file-buffer (expand-file-name "entries/deep.hel" root))
      (should (= (line-number-at-pos) 4))
      (set-buffer-modified-p nil))))

(ert-deftest helia-xref-test-falls-back-from-other-backend ()
  ;; Another backend (eglot's, say) that finds nothing: the helia one answers.
  (helia-xref-test--with-project
    (cl-defmethod xref-backend-identifier-at-point ((_ (eql helia-xref-test-other))) "x")
    (cl-defmethod xref-backend-definitions ((_ (eql helia-xref-test-other)) _id) nil)
    (setq-local xref-backend-functions
                (list (lambda () 'helia-xref-test-other) (lambda () 'helia)))
    (should (equal (helia-xref-test--jump "#starred" 2) '("star.hel" . "starred = 2")))))

(ert-deftest helia-xref-test-entry-without-file ()
  ;; A daemon's `entry.get' of an `@base' entry has a source but no path.
  (helia-xref-test--with-project
    (goto-char (point-max))
    (insert "#import \"@base/todo\": todo\n#todo\n")
    (cl-letf (((symbol-function 'helia-daemon-reachable-p) (lambda (_) t))
              ((symbol-function 'helia--rpc)
               (lambda (_root method params)
                 (should (equal method "entry.get"))
                 (pcase (cdr (assoc "id" params))
                   ("@base/todo" (list :id "@base/todo" :path nil :source "// todo\n#let todo = 1\n"))
                   (id (list :id id :path (format "entries/%s.hel" id))))))
              (kill-buffer-query-functions nil))
      (unwind-protect
          (progn
            (should (equal (helia-xref-test--jump "#todo\n" 2)
                           '("*helia source: @base/todo*" . "todo = 1")))
            (should (equal (helia-xref-test--jump "\"@base/todo\"" 2)
                           '("*helia source: @base/todo*" . "// todo")))
            (should (equal (helia-xref-test--jump "#foo(1)" 2) '("macros.hel" . "foo(x) = x"))))
        (when (get-buffer "*helia source: @base/todo*")
          (kill-buffer "*helia source: @base/todo*"))))))

(ert-deftest helia-xref-test-backend-in-helia-mode ()
  (with-temp-buffer
    (should-not (helia-xref-backend))
    (setq major-mode 'helia-mode)
    (should (eq (helia-xref-backend) 'helia))))

(provide 'helia-xref-test)

;;; helia-xref-test.el ends here
