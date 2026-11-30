;;; helia-edits-test.el --- Tests for helia-edits.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-edits-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: the `helia apply' argument list, and `helia-apply-edits' running a
;; fake `helia' in the project root, reporting its exit code and output in
;; *helia edits*, and reverting a visited entry the edits rewrote.

;;; Code:

(require 'ert)
(require 'helia-edits)

(ert-deftest helia-edits-command-flags ()
  (should (equal (helia-edits--command "/tmp/e.json" nil nil) '("apply" "/tmp/e.json")))
  (should (equal (helia-edits--command "/tmp/e.json" t t)
                 '("apply" "/tmp/e.json" "--force" "--dry-run"))))

(defun helia-edits-test--fake-helia (dir exit)
  "Write a fake helia into DIR that logs its args, rewrites a.hel and exits EXIT."
  (let ((f (expand-file-name "fake-helia" dir)))
    (with-temp-file f
      (insert "#!/bin/sh\n"
              "echo \"$@\" > args.txt\n"
              "echo 'status: \"done\"' > a.hel\n"
              "echo 'applied 1 edit'\n"
              (format "exit %d\n" exit)))
    (set-file-modes f #o755)
    f))

(ert-deftest helia-edits-apply-runs-in-root-and-reverts ()
  (let* ((root (make-temp-file "helia-edits" t))
         (entry (expand-file-name "a.hel" root)))
    (unwind-protect
        (progn
          (write-region "" nil (expand-file-name "helia.toml" root))
          (write-region "status: \"todo\"\n" nil entry)
          (let* ((visiting (find-file-noselect entry))
                 (helia-executable (helia-edits-test--fake-helia root 0))
                 (default-directory (file-name-as-directory root))
                 ;; Make the rewrite visible to modtime checks.
                 (_ (sleep-for 1.1))
                 (code (helia-apply-edits "e.json" t nil)))
            (should (= code 0))
            (should (string-match-p
                     "^apply .*/e\\.json --force$"
                     (with-temp-buffer
                       (insert-file-contents (expand-file-name "args.txt" root))
                       (string-trim (buffer-string)))))
            (should (string-match-p "applied 1 edit"
                                    (with-current-buffer "*helia edits*" (buffer-string))))
            (should (string-match-p "done" (with-current-buffer visiting (buffer-string))))
            (kill-buffer visiting)
            (let ((helia-executable (helia-edits-test--fake-helia root 1)))
              (should (= (helia-apply-edits "e.json") 1)))))
      (delete-directory root t))))

(provide 'helia-edits-test)
;;; helia-edits-test.el ends here
