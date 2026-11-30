;;; helia-structure-test.el --- Tests for helia-structure.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-structure-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; A fake daemon (a stub of `helia--rpc' recording every call) answers the
;; structure methods.  Covers: the dry-run-then-apply flow and its
;; parameters for each command (heading as `byte:N' of point, transclusion
;; line, refile destination and heading, archive age and mode), declining
;; the preview, reverting / killing / retargeting visited buffers, the
;; preview buffer, and the CLI argument lists used without a daemon.

;;; Code:

(require 'ert)
(require 'helia-structure)

(defvar helia-structure-test--calls nil)

(defun helia-structure-test--report (method dry files &rest extra)
  "A fake report for METHOD (DRY run) touching FILES, plus EXTRA keys."
  (append extra (list :op (pcase method ("entry.extract" "extract") ("entry.inline" "inline")
                          ("entry.refile" "refile") (_ "archive"))
                :dry_run (if dry t :json-false) :applied (if dry :json-false t)
                :files files :diff "--- a/x\n+++ b/x\n" :warnings nil :broken nil
                :rewritten nil :todos nil :paths (mapcar (lambda (f) (plist-get f :path)) files))))

(defmacro helia-structure-test--with-daemon (handler &rest body)
  "Run BODY with a fake daemon answering with HANDLER (METHOD PARAMS DRY)."
  (declare (indent 1))
  `(progn
     (setq helia-structure-test--calls nil)
     (cl-letf (((symbol-function 'helia-root-or-error) (lambda () "/f/"))
               ((symbol-function 'helia-daemon-reachable-p) (lambda (_) t))
               ((symbol-function 'display-buffer) #'ignore)
               ((symbol-function 'helia--rpc)
                (lambda (_root method &optional params)
                  (push (cons method params) helia-structure-test--calls)
                  (funcall ,handler method params
                           (eq (cdr (assoc "dry_run" params)) t)))))
       ,@body)))

(defun helia-structure-test--param (call key)
  (cdr (assoc key (cdr call))))

(defmacro helia-structure-test--in-entry (text &rest body)
  "Run BODY in a buffer visiting a temp entry file with TEXT."
  (declare (indent 1))
  `(let* ((dir (make-temp-file "helia-structure" t))
          (file (expand-file-name "str-0001.hel" dir)))
     (unwind-protect
         (progn
           (write-region ,text nil file)
           (with-current-buffer (find-file-noselect file)
             (unwind-protect (progn ,@body)
               (set-buffer-modified-p nil)
               (kill-buffer))))
       (delete-directory dir t))))

(ert-deftest helia-structure-extract-previews-then-applies ()
  (helia-structure-test--in-entry "= A\ntext\n== B <b>\nmore\n"
    (goto-char (point-min))
    (search-forward "more")
    (let ((helia-structure-confirm t)
          (heading (format "byte:%d" (1- (position-bytes (point)))))
          (applied-text "= A\ntext\n#helia.transclude(\"str-0002\", level: 2) <b>\n"))
      (helia-structure-test--with-daemon
          (lambda (method _params dry)
            (unless dry (write-region applied-text nil file))
            (helia-structure-test--report method dry
                                       (list (list :path file :action "modify")
                                             (list :path "/f/str-0002.hel" :action "create"))
                                       :new_id "str-0002"))
        (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
          (should (equal (helia-extract-section) "str-0002")))
        (let ((calls (reverse helia-structure-test--calls)))
          (should (= (length calls) 2))
          (should (equal (car (nth 0 calls)) "entry.extract"))
          (should (eq (helia-structure-test--param (nth 0 calls) "dry_run") t))
          (should (eq (helia-structure-test--param (nth 1 calls) "dry_run") :json-false))
          (should (equal (helia-structure-test--param (nth 0 calls) "id") "str-0001"))
          ;; Point is in `== B': the byte offset of point selects it.
          (should (equal (helia-structure-test--param (nth 0 calls) "heading") heading))
          (should-not (assoc "kind" (cdr (nth 0 calls)))))
        ;; The visiting buffer was reverted to the applied text.
        (should (equal (buffer-string) applied-text))
        (should (string-match-p "new entry str-0002"
                                (with-current-buffer helia-structure--buffer (buffer-string))))))))

(ert-deftest helia-structure-declining-applies-nothing ()
  (helia-structure-test--in-entry "= A\n"
    (helia-structure-test--with-daemon
        (lambda (method _p dry) (helia-structure-test--report method dry (list (list :path file :action "modify"))))
      (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) nil)))
        (should-not (helia-extract-section "todo" "my-id")))
      (should (= (length helia-structure-test--calls) 1))
      (let ((c (car helia-structure-test--calls)))
        (should (equal (helia-structure-test--param c "kind") "todo"))
        (should (equal (helia-structure-test--param c "new_id") "my-id"))))))

(ert-deftest helia-structure-inline-deletes-child-and-kills-its-buffer ()
  (let* ((dir (make-temp-file "helia-structure" t))
         (child (expand-file-name "str-0006.hel" dir))
         (child-buf (progn (write-region "child\n" nil child) (find-file-noselect child))))
    (unwind-protect
        (helia-structure-test--in-entry "= A\n\n#helia.transclude(\"str-0006\")\n"
          (goto-char (point-min))
          (forward-line 2)
          (let ((helia-structure-confirm nil))
            (helia-structure-test--with-daemon
                (lambda (method _p dry)
                  (helia-structure-test--report method dry
                                             (list (list :path file :action "modify")
                                                   (list :path child :action "delete"))
                                             :deleted "str-0006"))
              (helia-inline-transclusion t)
              (let ((c (car helia-structure-test--calls)))
                (should (= (length helia-structure-test--calls) 1))
                (should (equal (car c) "entry.inline"))
                (should (equal (helia-structure-test--param c "transclusion") "3"))
                (should (eq (helia-structure-test--param c "delete_child") t)))
              (should-not (buffer-live-p child-buf)))))
      (when (buffer-live-p child-buf) (kill-buffer child-buf))
      (delete-directory dir t))))

(ert-deftest helia-structure-refile-params ()
  (helia-structure-test--in-entry "= A\n== B\nx\n"
    (goto-char (point-max))
    (let ((helia-structure-confirm nil) (helia-structure-rewrite-links t))
      (helia-structure-test--with-daemon
          (lambda (method _p dry) (helia-structure-test--report method dry nil))
        (helia-refile-section "str-0004" "first")
        (let ((c (car helia-structure-test--calls)))
          (should (equal (car c) "entry.refile"))
          (should (equal (helia-structure-test--param c "to") "str-0004"))
          (should (equal (helia-structure-test--param c "after") "first"))
          (should (eq (helia-structure-test--param c "rewrite_external") t))
          (should (string-prefix-p "byte:" (helia-structure-test--param c "heading"))))
        (setq helia-structure-test--calls nil)
        (helia-refile-section "str-0004")
        (should-not (assoc "after" (cdar helia-structure-test--calls)))))))

(ert-deftest helia-structure-archive-lists-and-retargets-moved-buffers ()
  (let* ((dir (make-temp-file "helia-structure" t))
         (old (expand-file-name "str-0010.hel" dir))
         (new (expand-file-name "archive/str-0010.hel" dir)))
    (unwind-protect
        (progn
          (write-region "todo\n" nil old)
          (let ((buf (find-file-noselect old))
                (helia-structure-confirm t))
            (unwind-protect
                (helia-structure-test--with-daemon
                    (lambda (method _p dry)
                      (unless dry
                        (make-directory (file-name-directory new) t)
                        (rename-file old new))
                      (helia-structure-test--report
                       method dry (list (list :path old :action "move" :to new))
                       :todos (list (list :id "str-0010" :status "done" :title "Old" :date "2026-01-10"))))
                  (let (prompt)
                    (cl-letf (((symbol-function 'y-or-n-p) (lambda (p) (setq prompt p) t)))
                      (helia-archive-done "30d" "both"))
                    (should (string-match-p "1 todo" prompt)))
                  (let ((c (car (last helia-structure-test--calls))))
                    (should (equal (car c) "todos.archive"))
                    (should (equal (helia-structure-test--param c "older_than") "30d"))
                    (should (equal (helia-structure-test--param c "mode") "both")))
                  (should (equal (buffer-file-name buf) new))
                  (should (string-match-p "archive str-0010 \\[done\\] Old (2026-01-10)"
                                          (with-current-buffer helia-structure--buffer (buffer-string)))))
              (kill-buffer buf))))
      (delete-directory dir t))))

(ert-deftest helia-structure-cli-fallback-args ()
  (should (equal (helia-structure--cli-args "entry.extract"
                                         '(("id" . "a") ("heading" . "byte:4") ("kind" . "todo")
                                           ("dry_run" . t)))
                 '("extract" "a" "--heading" "byte:4" "--kind" "todo" "--dry-run" "--json")))
  (should (equal (helia-structure--cli-args "entry.inline"
                                         '(("id" . "a") ("transclusion" . "3") ("delete_child" . t)
                                           ("dry_run" . :json-false)))
                 '("inline" "a" "--transclusion" "3" "--delete-child" "--json")))
  (should (equal (helia-structure--cli-args "entry.refile" '(("id" . "a") ("heading" . "h") ("to" . "b")))
                 '("refile" "a" "--heading" "h" "--to" "b" "--json")))
  (should (equal (helia-structure--cli-args "todos.archive" '(("older_than" . "30d")))
                 '("archive" "--older-than" "30d" "--json")))
  ;; Without a daemon the CLI runs.
  (let (args)
    (cl-letf (((symbol-function 'helia-daemon-reachable-p) (lambda (_) nil))
              ((symbol-function 'helia--cli-json) (lambda (_root &rest a) (setq args a) '(:op "archive"))))
      (should (equal (helia-structure--call "/f/" "todos.archive" '(("dry_run" . t))) '(:op "archive")))
      (should (equal args '("archive" "--dry-run" "--json"))))))

(ert-deftest helia-structure-keys ()
  (should (eq (lookup-key helia-mode-map (kbd "C-c C-w")) #'helia-refile-section))
  (should (eq (lookup-key helia-mode-map (kbd "C-c C-x x")) #'helia-extract-section)))

(provide 'helia-structure-test)
;;; helia-structure-test.el ends here
