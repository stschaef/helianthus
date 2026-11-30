;;; helia-complete.el --- Completion in helia-mode through helia lsp -*- lexical-binding: t; -*-

;; This file is part of helia.

;;; Commentary:

;; Completion of entry IDs after `@' and inside `helia.link' /
;; `helia.transclude' / `helia.cite' / imports, of labels after `@id:',
;; of `helia.meta' fields and their values, and of tags, from `helia lsp'
;; through eglot.
;;
;; The server ranks: it matches what is typed against IDs and titles
;; (`binse' finds binary-search-tree), prefers notes in the same
;; directory, entries this one already links and recent edits, and sends
;; the best fifty, asking to be asked again as the prefix grows.  So the
;; client must not re-filter or re-sort: this file gives eglot's
;; completion category eglot's own pass-through style in helia buffers
;; (whatever `completion-category-overrides' says elsewhere), and turns on
;; company with no idle delay when it is installed.
;;
;; `helia-complete-mode' is on in every helia-mode buffer; set
;; `helia-complete-eglot' to nil to start eglot yourself.

;;; Code:

(require 'cl-lib)

(defvar eglot-server-programs)
(defvar company-idle-delay)
(defvar company-minimum-prefix-length)
(defvar company-backends)
(defvar helia-executable)
(declare-function eglot-ensure "eglot")
(declare-function company-mode "company")

(defgroup helia-complete nil
  "Completion in helia-mode."
  :group 'helia)

(defcustom helia-complete-eglot t
  "Whether helia-mode buffers start eglot with `helia lsp'."
  :type 'boolean)

(defcustom helia-complete-company t
  "Whether helia-mode buffers turn on company, when it is installed."
  :type 'boolean)

(defcustom helia-complete-idle-delay 0.0
  "Seconds of idle time before company pops up in helia-mode buffers.
The server answers in a few milliseconds, so there is nothing to wait for."
  :type 'number)

(defun helia-complete--server (&rest _)
  "The `helia lsp' command line, with the configured executable."
  (list (or (bound-and-true-p helia-executable) "helia") "lsp"))

(defconst helia-complete--program '(helia-mode . helia-complete--server)
  "The `eglot-server-programs' entry for helia-mode.")

(defun helia-complete--claim-server ()
  "Put helia's entry first in `eglot-server-programs'.
helia-mode derives from typst-ts-mode, so an entry for that mode (a
typst language server) would otherwise match helia buffers too."
  (setq eglot-server-programs
        (cons helia-complete--program
              (cl-remove helia-complete--program eglot-server-programs :test #'equal))))

(defun helia-complete--style ()
  "The completion style that keeps the server's matches and order."
  (if (assq 'eglot--dumb-flex completion-styles-alist) 'eglot--dumb-flex 'basic))

;;;###autoload
(define-minor-mode helia-complete-mode
  "Completion from `helia lsp' in this helia-mode buffer."
  :lighter nil
  (if helia-complete-mode
      (progn
        ;; The server has matched and ranked already.
        (setq-local completion-category-overrides
                    (cons `(eglot-capf (styles ,(helia-complete--style)))
                          (assq-delete-all 'eglot-capf
                                           (copy-sequence completion-category-overrides))))
        ;; Dictionary words are not what completion is for here.
        (remove-hook 'completion-at-point-functions #'ispell-completion-at-point t)
        (when (and helia-complete-company (require 'company nil t))
          (setq-local company-idle-delay helia-complete-idle-delay)
          (setq-local company-minimum-prefix-length 2)
          (setq-local company-backends '(company-capf))
          (company-mode 1))
        (when (and helia-complete-eglot buffer-file-name (require 'eglot nil t))
          (helia-complete--claim-server)
          (eglot-ensure)))
    (kill-local-variable 'completion-category-overrides)
    (when (bound-and-true-p company-mode)
      (company-mode -1))))

(with-eval-after-load 'eglot
  (helia-complete--claim-server))

(add-hook 'helia-mode-hook #'helia-complete-mode)

(provide 'helia-complete)

;;; helia-complete.el ends here
