;;; helia-notes-test.el --- Tests for helia-notes.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-notes-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: completion candidates (title, ID, kind and tags all matchable),
;; recent-first ordering, list rows (todo status, due, priority joined onto
;; `entries.list'), filters, grouping by tag, due-date ordering, and the
;; list buffer.  The daemon is stubbed.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia-notes)

(defconst helia-notes-test--entries
  (list (list :id "sss-0001" :title "Monoid" :kind "definition" :tags ["algebra"] :mtime 10)
        (list :id "sss-0002" :title "Buy flour" :kind "todo" :tags ["groceries" "status-pending"] :mtime 30)
        (list :id "sss-0003" :title "Write paper" :kind "todo" :tags [] :mtime 20)
        (list :id "sss-0004" :title "Old task" :kind "todo" :tags ["icebox"] :mtime 5)))

(defmacro helia-notes-test--with-stubs (&rest body)
  "Run BODY with `entries.list' and `query.run' stubbed."
  (declare (indent 0))
  `(cl-letf (((symbol-function 'helia--entries-list) (lambda (_root) helia-notes-test--entries))
             ((symbol-function 'helia--query-run)
              (lambda (_root program &optional _shape)
                (cond
                 ((string-prefix-p "?X, ?S, ?D -: todo" program)
                  (list (list :X '(:id "sss-0002") :S "pending" :D "2026-10-02")
                        (list :X '(:id "sss-0003") :S "in-progress" :D "2026-09-30T18:00:00")
                        (list :X '(:id "sss-0004") :S "done" :D "")))
                 ((string-match-p "priority" program)
                  (list (list :X '(:id "sss-0003") :P "high")))))))
     ,@body))

(ert-deftest helia-notes-test-candidate-matches-every-part ()
  (let ((c (helia-notes--candidate (nth 1 helia-notes-test--entries))))
    (dolist (part '("Buy flour" "sss-0002" "todo" ":groceries:status-pending"))
      (should (string-match-p (regexp-quote part) c)))))

(ert-deftest helia-notes-test-recent-first-then-mtime ()
  (let ((helia-notes-recent '("sss-0004" "sss-0001")))
    (should (equal (mapcar (lambda (e) (plist-get e :id)) (helia-notes--sorted helia-notes-test--entries))
                   '("sss-0004" "sss-0001" "sss-0002" "sss-0003")))))

(ert-deftest helia-notes-test-record-caps-and-dedups ()
  (let ((helia-notes-recent '("a" "b" "c"))
        (helia-notes-recent-max 3))
    (helia-notes--record "c")
    (should (equal helia-notes-recent '("c" "a" "b")))
    (helia-notes--record "d")
    (should (equal helia-notes-recent '("d" "c" "a")))))

(ert-deftest helia-notes-test-rows-join-todo-facts ()
  (helia-notes-test--with-stubs
    (let* ((rows (helia-notes--rows "/root/"))
           (by-id (lambda (id) (seq-find (lambda (r) (equal (plist-get r :id) id)) rows))))
      (should (= (length rows) 4))
      (should (equal (plist-get (funcall by-id "sss-0002") :due) "2026-10-02"))
      ;; A datetime due is cut to its date; an empty due is none.
      (should (equal (plist-get (funcall by-id "sss-0003") :due) "2026-09-30"))
      (should-not (plist-get (funcall by-id "sss-0004") :due))
      (should (equal (plist-get (funcall by-id "sss-0003") :priority) "high"))
      (should-not (plist-get (funcall by-id "sss-0001") :status))
      (should (equal (mapcar (lambda (r) (plist-get r :id)) (seq-filter #'helia-notes--active-p rows))
                     '("sss-0002" "sss-0003"))))))

(ert-deftest helia-notes-test-groups-skip-status-and-bookkeeping-tags ()
  (should (equal (helia-notes--group-of (nth 1 helia-notes-test--entries)) '("groceries")))
  (should (equal (helia-notes--group-of (nth 3 helia-notes-test--entries)) '("Other")))
  (should (equal (helia-notes--group-of (nth 2 helia-notes-test--entries)) '("Other"))))

(ert-deftest helia-notes-test-due-order-puts-undated-last ()
  (let ((a (list "a" ["2026-10-02" "" "" "" "" ""]))
        (b (list "b" ["" "" "" "" "" ""]))
        (c (list "c" ["2026-09-30" "" "" "" "" ""])))
    (should (equal (mapcar #'car (sort (list a b c) #'helia-notes--due<)) '("c" "a" "b")))
    ;; Grouped rows have the group first.
    (let ((g1 (list "a" ["x" "2026-10-02" "" "" "" "" ""]))
          (g2 (list "b" ["x" "2026-01-01" "" "" "" "" ""])))
      (should (helia-notes--due< g2 g1)))))

(ert-deftest helia-notes-test-agenda-and-grouped-lists ()
  (helia-notes-test--with-stubs
    (cl-letf (((symbol-function 'helia-notes--root) (lambda () "/root/")))
      (save-window-excursion
        (helia-notes-agenda)
        (should (derived-mode-p 'helia-notes-list-mode))
        ;; Soonest due first.
        (should (equal (mapcar #'car tabulated-list-entries) '("sss-0003" "sss-0002")))
        (helia-notes-query-todos)
        (should (equal (mapcar (lambda (e) (cons (car e) (substring-no-properties (aref (cadr e) 0))))
                               tabulated-list-entries)
                       '(("sss-0002" . "groceries") ("sss-0003" . "Other"))))
        (helia-notes-list-toggle-grouping)
        (should (= (length (cadr (car tabulated-list-entries))) 6))
        (helia-notes-list-narrow-status "in-progress")
        (should (equal (mapcar #'car tabulated-list-entries) '("sss-0003")))))))

(provide 'helia-notes-test)

(ert-deftest helia-notes-test-unlisted-hidden-unless-toggled ()
  (let ((helia-notes-test--entries
         (append helia-notes-test--entries
                 (list (list :id "sss-0009" :title "Agent log" :kind "note" :tags ["agent-authored"] :mtime 1))))
        (helia-notes-show-unlisted nil))
    (helia-notes-test--with-stubs
      (should-not (member "sss-0009" (mapcar (lambda (e) (plist-get e :id)) (helia-notes--entries "/root/"))))
      (let ((helia-notes-show-unlisted t))
        (should (member "sss-0009" (mapcar (lambda (e) (plist-get e :id)) (helia-notes--entries "/root/"))))))))

(defun helia-notes-test--goto-cell (id col)
  "Move to the cell of COL on ID's row."
  (goto-char (point-min))
  (while (not (equal (tabulated-list-get-id) id)) (forward-line))
  (while (not (equal (get-text-property (point) 'tabulated-list-column-name) col)) (forward-char)))

(ert-deftest helia-notes-test-list-ret-follows-the-cell ()
  (helia-notes-test--with-stubs
    (cl-letf (((symbol-function 'helia-notes--root) (lambda () "/root/")))
      (save-window-excursion
        (helia-notes-query-todos)
        ;; RET on a tag (group) lists the entries with that tag.
        (helia-notes-test--goto-cell "sss-0002" "Group")
        (helia-notes-list-dwim)
        (should (equal (car helia-notes--list-spec) "Tag: groceries"))
        (should (equal (mapcar #'car tabulated-list-entries) '("sss-0002")))
        (should (equal helia-notes--list-root "/root/"))
        ;; ... on a status, the entries with that status; on a due date, those due then.
        (helia-notes-test--goto-cell "sss-0002" "Status")
        (helia-notes-list-dwim)
        (should (equal (car helia-notes--list-spec) "Status: pending"))
        (helia-notes-test--goto-cell "sss-0002" "Due")
        (helia-notes-list-dwim)
        (should (equal (car helia-notes--list-spec) "Due: 2026-10-02"))
        ;; ... on the title, the entry's preview; C-RET opens the source.
        (let (previewed)
          (cl-letf (((symbol-function 'helia-view-entry) (lambda (root id) (setq previewed (list root id)))))
            (helia-notes-test--goto-cell "sss-0002" "Title")
            (helia-notes-list-dwim))
          (should (equal previewed '("/root/" "sss-0002"))))
        (should (eq (key-binding (kbd "C-<return>")) #'helia-notes-list-open))))))

;;; helia-notes-test.el ends here
