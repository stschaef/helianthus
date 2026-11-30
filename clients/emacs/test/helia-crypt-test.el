;;; helia-crypt-test.el --- Tests for helia-crypt.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-crypt-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Open / edit / save round trip of an encrypted entry through a fake `helia'
;; CLI (its "encryption" is "ENC:" + base64), plus `helia--entry-path'
;; finding `<id>.hel.age' and creating a new encrypted file.

;;; Code:

(require 'ert)
(require 'helia)
(require 'helia-crypt)

(defconst helia-crypt-test--fake
  "#!/bin/sh
# fake helia: decrypt --stdout FILE | encrypt --stdin FILE
echo \"$@\" >> \"$(dirname \"$0\")/calls.log\"
case \"$1\" in
  decrypt) tail -c +5 \"$3\" | base64 -d ;;
  encrypt) { printf 'ENC:'; base64 | tr -d '\\n'; } > \"$3\" ;;
  *) echo \"unexpected $1\" >&2; exit 2 ;;
esac
")

(defmacro helia-crypt-test--with-project (root &rest body)
  "Run BODY with ROOT bound to a temp project and a fake `helia'."
  (declare (indent 1))
  `(let* ((,root (file-name-as-directory (make-temp-file "helia-crypt" t)))
          (fake (expand-file-name "fake-helia" ,root))
          (helia-executable fake)
          (auto-save-default t))
     (unwind-protect
         (progn
           (with-temp-file (expand-file-name "helia.toml" ,root) (insert "[project]\nentries = [\"entries\"]\n"))
           (make-directory (expand-file-name "entries" ,root))
           (with-temp-file fake (insert helia-crypt-test--fake))
           (set-file-modes fake #o755)
           ,@body)
       (dolist (b (buffer-list))
         (when (and (buffer-file-name b) (string-prefix-p ,root (buffer-file-name b)))
           (with-current-buffer b (set-buffer-modified-p nil))
           (kill-buffer b)))
       (delete-directory ,root t))))

(defun helia-crypt-test--enc (text)
  "The fake ciphertext of TEXT."
  (concat "ENC:" (base64-encode-string (encode-coding-string text 'utf-8) t)))

(defun helia-crypt-test--raw (file)
  "Raw bytes of FILE, bypassing handlers."
  (with-temp-buffer
    (set-buffer-multibyte nil)
    (let ((inhibit-file-name-handlers '(helia-crypt-file-handler))
          (inhibit-file-name-operation 'insert-file-contents))
      (insert-file-contents-literally file))
    (buffer-string)))

(ert-deftest helia-crypt-open-edit-save-round-trip ()
  (helia-crypt-test--with-project root
    (let* ((file (expand-file-name "entries/sec-0001.hel.age" root))
           (plain "#helia.meta(title: [Säkret])\n\nDiary.\n"))
      (let ((inhibit-file-name-handlers (quote (helia-crypt-file-handler)))
            (inhibit-file-name-operation (quote write-region)))
        (with-temp-file file (insert (helia-crypt-test--enc plain))))
      (let ((buf (find-file-noselect file)))
        (with-current-buffer buf
          (should (equal (buffer-string) plain))
          (should (derived-mode-p 'helia-mode))
          (should-not (buffer-modified-p))
          (should-not buffer-auto-save-file-name)
          (should backup-inhibited)
          (goto-char (point-max))
          (insert "More secrets.\n")
          (save-buffer)
          (should-not (buffer-modified-p))
          (should (equal (helia-crypt-test--raw file) (helia-crypt-test--enc (concat plain "More secrets.\n"))))
          (should-not (string-match-p "secrets" (helia-crypt-test--raw file)))
          ;; revert reads it back through the handler
          (revert-buffer t t)
          (should (equal (buffer-string) (concat plain "More secrets.\n")))))
      ;; No plaintext siblings (auto-save, backup, .hel).
      (dolist (f (directory-files (expand-file-name "entries" root)))
        (should-not (string-match-p "\\`#\\|~\\'\\|\\.hel\\'" f)))
      (let ((calls (with-temp-buffer (insert-file-contents (expand-file-name "calls.log" root)) (buffer-string))))
        (should (string-match-p "^decrypt --stdout .*sec-0001\\.hel\\.age$" calls))
        (should (string-match-p "^encrypt --stdin .*sec-0001\\.hel\\.age$" calls))))))

(ert-deftest helia-crypt-new-file-and-entry-path ()
  (helia-crypt-test--with-project root
    (let ((file (expand-file-name "entries/new-0001.hel.age" root)))
      (with-current-buffer (find-file-noselect file)
        (should (equal (buffer-string) ""))
        (insert "#helia.meta(title: [New])\n")
        (save-buffer))
      (should (equal (helia-crypt-test--raw file) (helia-crypt-test--enc "#helia.meta(title: [New])\n")))
      ;; CLI fallback of helia--entry-path (no :path) finds the .hel.age file.
      (should (equal (helia--entry-path root "new-0001") file))
      (should-error (helia--entry-path root "missing-0001")))))

(ert-deftest helia-crypt-decrypt-failure-is-an-error ()
  (helia-crypt-test--with-project root
    (let ((file (expand-file-name "entries/bad-0001.hel.age" root)))
      (with-temp-file file (insert "x"))
      (with-temp-file (expand-file-name "fake-helia" root)
        (insert "#!/bin/sh\necho 'helia: cannot decrypt bad-0001.hel.age: none of the identities' >&2\nexit 1\n"))
      (should-error (find-file-noselect file) :type 'error))))

(provide 'helia-crypt-test)

;;; helia-crypt-test.el ends here
