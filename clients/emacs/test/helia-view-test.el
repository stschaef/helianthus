;;; helia-view-test.el --- Tests for helia-view.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-view-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: targets recorded from the rendered HTML (entry links, the
;; author, tags, status, kind, date, source path, plain links), the page
;; each target leads to (and its Datalog program), following with RET,
;; history, listings, and target motion.  The daemon is stubbed.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia)

(defconst helia-view-test--html
  "<div class=\"helia-page\"><article><header class=\"helia-header\" data-entry=\"sss-00AD\">
<h2 class=\"helia-heading\">Finish parsing</h2>
<div class=\"helia-meta\"><span class=\"helia-date\">2026-04-20</span> · <span class=\"helia-author\"><a class=\"helia-entry-link\" href=\"stevenschaefer.html\" data-entry=\"stevenschaefer\">Steven Schaefer</a></span> · <span class=\"helia-tags\"><span class=\"helia-tag\" data-tag=\"parsing\">parsing</span> <span class=\"helia-tag\" data-tag=\"say &quot;hi&quot;\">quoted</span></span></div>
<div class=\"helia-todo-status\" data-status=\"cancelled\"><span class=\"helia-status\" data-status=\"cancelled\">☒ cancelled</span></div>
</header>
<p>See the <a class=\"helia-entry-link\" href=\"sss-00A3.html\" data-entry=\"sss-00A3\">plan</a> and <a href=\"https://example.org/\">elsewhere</a>.</p>
<footer><span class=\"helia-kind\">todo</span> <span class=\"helia-path\">entries/sss-00AD.hel</span></footer>
</article></div>"
  "A trimmed `entry.render' result.")

(defvar helia-view-test--queries nil
  "Datalog programs run by the stubbed `helia--query-run', most recent first.")

(defmacro helia-view-test--with-stubs (&rest body)
  "Run BODY with `entry.render' and `query.run' stubbed."
  (declare (indent 0))
  ;; A fixed width: batch Emacs' window is narrow enough to wrap every word.
  `(let ((helia-view-test--queries nil)
         (shr-width 200)
         (shr-max-width nil)
         (shr-use-fonts nil))
     (cl-letf (((symbol-function 'helia--entry-render)
                (lambda (_root id)
                  (if (equal id "sss-00AD")
                      helia-view-test--html
                    (format "<h2>%s</h2><p>body of %s</p>" id id))))
               ((symbol-function 'helia--query-run)
                (lambda (_root program &optional _shape)
                  (push program helia-view-test--queries)
                  (if (string-prefix-p "?X -: entry ?X" program)
                      (list (list :X (list :id "stevenschaefer" :title "Steven Schaefer")))
                    (list (list :X (list :id "sss-0001" :title "One & <two>"))
                          (list :X (list :id "sss-0002" :title "Two")))))))
       (with-temp-buffer
         (helia-view-mode)
         (setq helia-view--root "/root/")
         (helia-view--go (cons 'entry "sss-00AD"))
         ,@body))))

(defun helia-view-test--targets ()
  "The distinct targets of the buffer, in order."
  (let (acc)
    (dotimes (i (- (point-max) (point-min)))
      (let ((tg (helia-view-target-at (+ (point-min) i))))
        (when (and tg (not (equal tg (car acc))))
          (push tg acc))))
    (nreverse acc)))

(defun helia-view-test--goto (target)
  "Move point to the first character of TARGET."
  (goto-char (point-min))
  (while (and (not (eobp)) (not (equal (helia-view-target-at (point)) target)))
    (forward-char))
  (should (equal (helia-view-target-at (point)) target)))

(ert-deftest helia-view-test-targets-from-html ()
  (helia-view-test--with-stubs
    (should (equal (helia-view-test--targets)
                   '((date . "2026-04-20")
                     (author . "stevenschaefer")
                     (tag . "parsing")
                     (tag . "say \"hi\"")
                     (status . "cancelled")
                     (entry . "sss-00A3")
                     (url . "https://example.org/")
                     (kind . "todo")
                     (path . "entries/sss-00AD.hel"))))))

(ert-deftest helia-view-test-no-shr-keymap-on-links ()
  ;; shr's link keymap would shadow RET (and evil's state maps).
  (helia-view-test--with-stubs
    (helia-view-test--goto '(entry . "sss-00A3"))
    (should-not (get-text-property (point) 'keymap))
    (should (eq (key-binding (kbd "RET")) #'helia-view-dwim))))

(ert-deftest helia-view-test-target-pages ()
  (helia-view-test--with-stubs
    (should (equal (helia-view--target-page '(entry . "x")) '(entry . "x")))
    (should (equal (helia-view--target-page '(tag . "say \"hi\""))
                   '("Tag: say \"hi\"" "?X -: tag ?X \"say \\\"hi\\\"\"" nil)))
    (should (equal (helia-view--target-page '(status . "done"))
                   '("Status: done" "?X -: meta ?X \"status\" \"done\"" nil)))
    (should (equal (helia-view--target-page '(kind . "todo"))
                   '("Kind: todo" "?X -: kind ?X \"todo\"" nil)))
    (should (equal (helia-view--target-page '(date . "2026-04-20"))
                   '("Date: 2026-04-20"
                     "?X -: date ?X ?D, ?D >= date-add \"2026-04-20\" 0, ?D < date-add \"2026-04-20\" 1"
                     nil)))
    ;; An author links to their person entry when there is one.
    (should (equal (helia-view--target-page '(author . "stevenschaefer"))
                   '("Author: stevenschaefer" "?X -: author ?X \"stevenschaefer\"" "stevenschaefer")))))

(ert-deftest helia-view-test-follow-tag-lists-entries ()
  (helia-view-test--with-stubs
    (helia-view-test--goto '(tag . "parsing"))
    (helia-view-dwim)
    (should (equal (car helia-view-test--queries) "?X -: tag ?X \"parsing\""))
    (should (equal (car helia-view--page) "Tag: parsing"))
    (should (string-match-p "2 entries" (buffer-string)))
    ;; Titles are escaped into the HTML and come back as text.
    (should (string-match-p "One & <two>" (buffer-string)))
    ;; Listed entries are followable in turn.
    (should (member '(entry . "sss-0001") (helia-view-test--targets)))
    (helia-view-test--goto '(entry . "sss-0002"))
    (helia-view-dwim)
    (should (equal helia-view--page '(entry . "sss-0002")))))

(ert-deftest helia-view-test-follow-author-status-kind-date ()
  (helia-view-test--with-stubs
    (dolist (case '(((author . "stevenschaefer") . "Author: stevenschaefer")
                    ((status . "cancelled") . "Status: cancelled")
                    ((kind . "todo") . "Kind: todo")
                    ((date . "2026-04-20") . "Date: 2026-04-20")))
      (helia-view-test--goto (car case))
      (helia-view-dwim)
      (should (equal (car helia-view--page) (cdr case)))
      (helia-view-back)
      (should (equal helia-view--page '(entry . "sss-00AD"))))
    ;; The author page links to the person entry.
    (helia-view-test--goto '(author . "stevenschaefer"))
    (helia-view-dwim)
    (helia-view-test--goto '(entry . "stevenschaefer"))))

(ert-deftest helia-view-test-history ()
  (helia-view-test--with-stubs
    (helia-view-test--goto '(entry . "sss-00A3"))
    (helia-view-dwim)
    (should (equal helia-view--page '(entry . "sss-00A3")))
    (should (string-match-p "body of sss-00A3" (buffer-string)))
    (helia-view-back)
    (should (equal helia-view--page '(entry . "sss-00AD")))
    (should-error (helia-view-back) :type 'user-error)
    (helia-view-forward)
    (should (equal helia-view--page '(entry . "sss-00A3")))
    (should-error (helia-view-forward) :type 'user-error)
    ;; Following from the middle of the history drops the forward pages.
    (helia-view-back)
    (helia-view-test--goto '(tag . "parsing"))
    (helia-view-dwim)
    (should-not helia-view--forward)
    (should (= (length helia-view--back) 1))))

(ert-deftest helia-view-test-follow-path-and-url ()
  (helia-view-test--with-stubs
    (let (visited browsed)
      (cl-letf (((symbol-function 'find-file) (lambda (f) (setq visited f)))
                ((symbol-function 'browse-url) (lambda (u &rest _) (setq browsed u))))
        (helia-view-test--goto '(path . "entries/sss-00AD.hel"))
        (helia-view-dwim)
        (should (equal visited "/root/entries/sss-00AD.hel"))
        (helia-view-test--goto '(url . "https://example.org/"))
        (helia-view-dwim)
        (should (equal browsed "https://example.org/"))))))

(ert-deftest helia-view-test-dwim-on-plain-text-errors ()
  (helia-view-test--with-stubs
    (goto-char (point-min))
    (search-forward "See the")
    (should-error (helia-view-dwim) :type 'user-error)))

(ert-deftest helia-view-test-next-and-previous-target ()
  (helia-view-test--with-stubs
    (goto-char (point-min))
    (helia-view-next-target)
    (should (equal (helia-view-target-at (point)) '(date . "2026-04-20")))
    (helia-view-next-target)
    (should (equal (helia-view-target-at (point)) '(author . "stevenschaefer")))
    (helia-view-next-target 2)
    (should (equal (helia-view-target-at (point)) '(tag . "say \"hi\"")))
    ;; Previous lands on the start of the previous target, not inside it.
    (helia-view-previous-target)
    (should (equal (helia-view-target-at (point)) '(tag . "parsing")))
    (should-not (equal (helia-view-target-at (1- (point))) '(tag . "parsing")))))

(ert-deftest helia-view-test-backlinks-page ()
  (helia-view-test--with-stubs
    (helia-view-backlinks)
    (should (equal helia-view--page
                   '("Backlinks: sss-00AD" "?X -: link ?X \"sss-00AD\"" "sss-00AD")))))

(provide 'helia-view-test)

;; C-RET opens the source of the entry at point, else of the page.
(ert-deftest helia-view-test-c-ret-opens-source ()
  (helia-view-test--with-stubs
    (let (visited)
      (cl-letf (((symbol-function 'find-file) (lambda (f) (setq visited f)))
                ((symbol-function 'helia--entry-path) (lambda (_root id &optional _) (concat "/root/" id ".hel"))))
        (should (eq (key-binding (kbd "C-<return>")) #'helia-view-edit))
        (helia-view-test--goto '(entry . "sss-00A3"))
        (call-interactively (key-binding (kbd "C-<return>")))
        (should (equal visited "/root/sss-00A3.hel"))
        (helia-view-test--goto '(tag . "parsing"))
        (call-interactively (key-binding (kbd "C-<return>")))
        (should (equal visited "/root/sss-00AD.hel"))))))

;; `gd' (M-. outside evil) opens the source: a definition at its `#let'.
(defconst helia-view-test--defs-html
  "<h2>Macros</h2><p>See <a class=\"helia-entry-link\" data-entry=\"other\">other</a>.</p>
<footer><details class=\"helia-definitions\"><summary>Definitions</summary>
<div class=\"helia-def\" data-name=\"cat\" data-kind=\"function\"><div class=\"helia-def-head\"><span class=\"helia-def-name\"><code>cat</code></span> <span class=\"helia-def-kind\" data-kind=\"function\">function</span></div>
<pre><code>#let cat(c) = c</code></pre></div>
<div class=\"helia-def\" data-name=\"b\" data-kind=\"value\"><code>b</code> <a class=\"helia-entry-link\" data-entry=\"inside\">inside</a></div>
</details></footer>"
  "An `entry.render' result with a Definitions footer.")

(ert-deftest helia-view-test-goto-definition ()
  (let* ((dir (make-temp-file "helia-view-test-" t))
         (file (expand-file-name "macros.hel" dir))
         (shr-width 200) (shr-max-width nil) (shr-use-fonts nil)
         (auto-mode-alist nil))
    (with-temp-file file (insert "#import \"x\": *\n#let (a, b) = (1, 2)\n#let cat(c) = c\n"))
    (unwind-protect
        (cl-letf (((symbol-function 'helia--entry-render) (lambda (_root _id) helia-view-test--defs-html))
                  ((symbol-function 'helia--entry-path)
                   (lambda (_root id &optional _) (if (equal id "macros") file (concat "/root/" id ".hel")))))
          (with-temp-buffer
            (helia-view-mode)
            (setq helia-view--root dir)
            (helia-view--go (cons 'entry "macros"))
            (should (eq (key-binding (kbd "M-.")) #'helia-view-goto-definition))
            ;; Each item is a target, except what is followable inside it.
            (should (equal (helia-view-test--targets)
                           '((entry . "other") (def . "cat") (def . "b") (entry . "inside") (def . "b"))))
            (let ((view (current-buffer)))
              (cl-flet ((gd (target)
                          (with-current-buffer view
                            (helia-view-test--goto target)
                            (let (visited)
                              (cl-letf (((symbol-function 'find-file)
                                         (lambda (f) (setq visited f) (set-buffer (find-file-noselect f)))))
                                (helia-view-goto-definition))
                              (cons visited (and (equal visited file)
                                                 (buffer-substring-no-properties (point) (line-end-position))))))))
                (should (equal (gd '(def . "cat")) (cons file "cat(c) = c")))
                (should (equal (gd '(def . "b")) (cons file "b) = (1, 2)")))
                (should (equal (gd '(entry . "other")) '("/root/other.hel")))
                ;; Anywhere else: the page's own source.
                (with-current-buffer view (goto-char (point-min)))
                (should (equal (car (gd nil)) file))
                ;; RET on a definition goes to it too; RET elsewhere is unchanged.
                (with-current-buffer view
                  (helia-view-test--goto '(def . "cat"))
                  (let (visited)
                    (cl-letf (((symbol-function 'find-file) (lambda (f) (setq visited f))))
                      (helia-view-dwim))
                    (should (equal visited file)))
                  (helia-view-test--goto '(entry . "other"))
                  (helia-view-dwim)
                  (should (equal helia-view--page '(entry . "other"))))))))
      (when-let* ((b (get-file-buffer file))) (kill-buffer b))
      (delete-directory dir t))))

;;; helia-view-test.el ends here
