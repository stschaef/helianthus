;;; helia-crypt.el --- Transparent editing of encrypted helia entries -*- lexical-binding: t -*-

;;; Commentary:

;; Encrypted entries are stored as `<id>.hel.age' (age format; see
;; docs/manual/storage.md, "Encryption").  Like `epa-file', this installs a
;; `file-name-handler-alist' entry so that visiting such a file decrypts it
;; into an `helia-mode' buffer, and saving re-encrypts:
;;
;; - reading: the daemon's `encryption.decrypt' when a daemon is reachable,
;;   else `helia decrypt --stdout FILE';
;; - writing: `encryption.save', else `helia encrypt --stdin FILE' (the text is
;;   piped, never written to disk in plaintext).
;;
;; Auto-save and backups are turned off in these buffers (auto-save files
;; would hold plaintext).  The identity comes from the environment of the
;; process doing the work: `HELIA_AGE_IDENTITY' (or `[encryption] identity')
;; for the CLI, the daemon's own environment for the daemon.
;;
;; `helia-find' lists encrypted entries (the daemon reports their `.hel.age'
;; path; titles only when decryptable); the CLI fallback of
;; `helia--entry-path' also finds `<id>.hel.age'.
;;
;; Disable with `helia-crypt-disable'.

;;; Code:

(require 'helia)

(defgroup helia-crypt nil
  "Transparent editing of encrypted helia entries."
  :group 'helia)

(defconst helia-crypt-file-regexp "\\.\\(?:hel\\|fx\\)\\.age\\'"
  "File names of encrypted entries.")

(defcustom helia-crypt-use-daemon t
  "Non-nil means use a reachable daemon for decrypting and saving."
  :type 'boolean
  :group 'helia-crypt)

(defun helia-crypt--root (file)
  "Project root of FILE, or signal an error."
  (or (helia-root (file-name-directory file))
      (error "helia-crypt: %s is not inside a project" file)))

(defun helia-crypt--stem (file)
  "Entry ID of encrypted entry FILE."
  (let ((name (file-name-nondirectory file)))
    (replace-regexp-in-string "\\.\\(?:hel\\|fx\\)\\.age\\'" "" name)))

(defun helia-crypt--daemon-p (root)
  "Whether to use the daemon for ROOT."
  (and helia-crypt-use-daemon (helia-daemon-reachable-p root)))

(defun helia-crypt--decrypt (file)
  "Return the decrypted text of FILE."
  (let ((root (helia-crypt--root file)))
    (if (helia-crypt--daemon-p root)
        (plist-get (helia--rpc root "encryption.decrypt" (list (cons "id" (helia-crypt--stem file))))
                   :text)
      (let ((coding-system-for-read 'utf-8-unix)
            (coding-system-for-write 'utf-8-unix)
            (inhibit-file-name-handlers (cons 'helia-crypt-file-handler inhibit-file-name-handlers)))
        (helia--cli-buffer root (list "decrypt" "--stdout" file))))))

(defun helia-crypt--encrypt (file text)
  "Encrypt TEXT into FILE."
  (let ((root (helia-crypt--root file)))
    (if (helia-crypt--daemon-p root)
        (helia--rpc root "encryption.save" (list (cons "path" file) (cons "text" text)))
      (let ((default-directory root)
            (coding-system-for-read 'utf-8-unix)
            (coding-system-for-write 'utf-8-unix)
            (inhibit-file-name-handlers (cons 'helia-crypt-file-handler inhibit-file-name-handlers))
            (err-file (make-temp-file "helia-err")))
        (unwind-protect
            (with-temp-buffer
              (insert text)
              (let ((status (call-process-region (point-min) (point-max) helia-executable
                                                 t (list t err-file) nil
                                                 "encrypt" "--stdin" file)))
                (unless (eql status 0)
                  (error "helia-crypt: `helia encrypt --stdin %s' failed (%s): %s" file status
                         (with-temp-buffer (insert-file-contents err-file) (string-trim (buffer-string)))))))
          (ignore-errors (delete-file err-file)))))))

(defun helia-crypt--protect-buffer ()
  "Never write plaintext of the current buffer through auto-save or backups."
  (when (and buffer-file-name (string-match-p helia-crypt-file-regexp buffer-file-name))
    (auto-save-mode -1)
    (setq-local backup-inhibited t)
    (setq-local buffer-auto-save-file-name nil)))

(defun helia-crypt--real (operation args)
  "Run OPERATION with ARGS without this handler."
  (let ((inhibit-file-name-handlers
         (cons 'helia-crypt-file-handler
               (and (eq inhibit-file-name-operation operation) inhibit-file-name-handlers)))
        (inhibit-file-name-operation operation))
    (apply operation args)))

(defun helia-crypt--insert-file-contents (file &optional visit beg end replace)
  "Decrypting `insert-file-contents' for FILE (VISIT BEG END REPLACE as usual)."
  (barf-if-buffer-read-only)
  (setq file (expand-file-name file))
  (when visit
    (setq buffer-file-name file))
  (unless (file-exists-p file)
    (when visit (set-buffer-modified-p nil))
    (signal 'file-missing (list "Opening input file" "No such file or directory" file)))
  (let ((text (helia-crypt--decrypt file)))
    (when (or beg end)
      (setq text (substring text (or beg 0) (and end (min end (length text))))))
    (when replace
      (erase-buffer))
    (save-excursion (insert text))
    (when visit
      (set-visited-file-modtime)
      (set-buffer-modified-p nil)
      (helia-crypt--protect-buffer))
    (list file (length text))))

(defun helia-crypt--write-region (start end file &optional append visit _lockname _mustbenew)
  "Encrypting `write-region' of START..END to FILE (APPEND VISIT as usual)."
  (when append
    (error "helia-crypt: cannot append to an encrypted entry"))
  (setq file (expand-file-name file))
  (let ((text (cond ((null start) (save-restriction (widen) (buffer-string)))
                    ((stringp start) start)
                    (t (buffer-substring-no-properties start end)))))
    (helia-crypt--encrypt file (substring-no-properties text)))
  (cond ((eq visit t)
         (setq buffer-file-name file)
         (set-visited-file-modtime)
         (set-buffer-modified-p nil))
        ((stringp visit)
         (setq buffer-file-name visit)
         (set-visited-file-modtime)
         (set-buffer-modified-p nil)))
  (when (or (eq visit t) (null visit) (stringp visit))
    (message "Wrote %s (encrypted)" file))
  nil)

(defun helia-crypt-file-handler (operation &rest args)
  "File name handler for encrypted helia entries (OPERATION with ARGS)."
  (save-match-data
    (pcase operation
      ('insert-file-contents (apply #'helia-crypt--insert-file-contents args))
      ('write-region (apply #'helia-crypt--write-region args))
      (_ (helia-crypt--real operation args)))))

(put 'helia-crypt-file-handler 'safe-magic t)
(put 'helia-crypt-file-handler 'operations '(insert-file-contents write-region))

(defun helia-crypt--entry-path (orig root id &optional entry)
  "Around advice for ORIG `helia--entry-path' (ROOT ID ENTRY): find `ID.hel.age'."
  (condition-case err
      (funcall orig root id entry)
    (error
     (or (car (directory-files-recursively
               root (concat "\\`" (regexp-quote id) "\\.\\(?:hel\\|fx\\)\\.age\\'")))
         (signal (car err) (cdr err))))))

(defun helia-crypt-enable ()
  "Visit `.hel.age' files decrypted, in `helia-mode'."
  (interactive)
  (add-to-list 'file-name-handler-alist (cons helia-crypt-file-regexp #'helia-crypt-file-handler))
  (add-to-list 'auto-mode-alist (cons helia-crypt-file-regexp #'helia-mode))
  (add-hook 'find-file-hook #'helia-crypt--protect-buffer)
  (advice-add 'helia--entry-path :around #'helia-crypt--entry-path))

(defun helia-crypt-disable ()
  "Stop decrypting `.hel.age' files."
  (interactive)
  (setq file-name-handler-alist (rassq-delete-all #'helia-crypt-file-handler file-name-handler-alist))
  (setq auto-mode-alist (rassq-delete-all #'helia-mode (copy-sequence auto-mode-alist)))
  (add-to-list 'auto-mode-alist '("\\.\\(?:hel\\|fx\\)\\'" . helia-mode))
  (remove-hook 'find-file-hook #'helia-crypt--protect-buffer)
  (advice-remove 'helia--entry-path #'helia-crypt--entry-path))

(helia-crypt-enable)

(provide 'helia-crypt)

;;; helia-crypt.el ends here
