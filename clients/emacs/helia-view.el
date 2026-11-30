;;; helia-view.el --- Browse rendered entries inside Emacs -*- lexical-binding: t; -*-

;; `helia-view-mode' shows an entry rendered by the daemon (`entry.render')
;; and makes everything in it followable with RET, in Emacs and evil alike:
;;
;;   entry link          -> that entry, in the same buffer
;;   author              -> entries by that author (with a link to their page)
;;   tag                 -> entries with that tag
;;   status, kind, date  -> entries with that status / kind / date
;;   source path         -> the entry's .hel file
;;   any other link      -> `browse-url'
;;
;; C-RET (or `e') opens the source instead: of the entry link at point, else
;; of the entry shown.  `gd' under evil (M-. otherwise) does the same, and on
;; an item of the Definitions footer goes to its `#let' in the source.
;; Listings are pages too, so the history (`l'/`r', or C-o and H/L
;; under evil) moves through entries and listings alike.  Targets come from
;; the data-* attributes helia puts on the rendered HTML: shr drops those,
;; so the `a', `span' and `div' renderers below record them as the
;; `helia-target' text property, whose value is (TYPE . VALUE); a definition
;; item is (def . NAME).

;;; Code:

(require 'cl-lib)
(require 'dom)
(require 'shr)
(require 'subr-x)

(declare-function helia-root-or-error "helia")
(declare-function helia--entry-render "helia")
(declare-function helia--entry-path "helia")
(declare-function helia--entry-backlinks "helia")
(declare-function helia--query-run "helia")
(declare-function helia--row-entry-ref "helia")
(declare-function helia--preview-url "helia")
(declare-function helia--let-regexp "helia-xref")

(defface helia-view-target
  '((t :inherit link :underline nil))
  "Face for followable tags, statuses, kinds and dates in `helia-view-mode'."
  :group 'helia)

(defvar-local helia-view--root nil
  "Project root of the entries shown in this buffer.")

(defvar-local helia-view--page nil
  "The page shown: (entry . ID) or (list TITLE PROGRAM LINK).")

(defvar-local helia-view--back nil
  "Pages before `helia-view--page', most recent first.")

(defvar-local helia-view--forward nil
  "Pages after `helia-view--page', nearest first.")

;;; Rendering

(defun helia-view--classes (dom)
  "The classes of DOM, as a list of strings."
  (split-string (or (dom-attr dom 'class) "")))

(defun helia-view--mark (start target &optional face)
  "Record TARGET on the text from START to point, with FACE if given."
  (when (and target (< start (point)))
    (put-text-property start (point) 'helia-target target)
    (when face
      (add-face-text-property start (point) face))))

(defun helia-view--tag-a (dom)
  "Render an `a' element DOM, recording entry links as targets."
  (let ((start (point)))
    (shr-tag-a dom)
    (when-let* ((id (dom-attr dom 'data-entry)))
      (helia-view--mark start (cons 'entry id)))))

(defun helia-view--span-target (dom)
  "The target of a helia `span' DOM, or nil."
  (let ((classes (helia-view--classes dom)))
    (cond
     ((member "helia-tag" classes) (cons 'tag (dom-attr dom 'data-tag)))
     ((member "helia-status" classes) (cons 'status (dom-attr dom 'data-status)))
     ((member "helia-kind" classes) (cons 'kind (string-trim (dom-texts dom ""))))
     ((member "helia-date" classes) (cons 'date (string-trim (dom-texts dom ""))))
     ((member "helia-path" classes) (cons 'path (string-trim (dom-texts dom ""))))
     ((member "helia-author" classes)
      ;; The author's name is the ID of their person entry, when linked.
      (let ((a (car (dom-by-tag dom 'a))))
        (cons 'author (or (and a (dom-attr a 'data-entry))
                          (string-trim (dom-texts dom "")))))))))

(defun helia-view--tag-span (dom)
  "Render a `span' element DOM, recording helia metadata as targets."
  (let ((start (point))
        (target (helia-view--span-target dom)))
    (if (fboundp 'shr-tag-span) (shr-tag-span dom) (shr-generic dom))
    ;; An author's name renders as an entry link: the author target wins.
    (helia-view--mark start target (and target (not (eq (car target) 'author))
                                        'helia-view-target))))

(defun helia-view--tag-div (dom)
  "Render a `div' element DOM, recording definition items as targets."
  (let ((start (point)))
    (shr-tag-div dom)
    (when-let* (((member "helia-def" (helia-view--classes dom)))
                (name (dom-attr dom 'data-name)))
      ;; Only where nothing inside is followable already.
      (let ((pos start))
        (while (< pos (point))
          (let ((next (next-single-property-change pos 'helia-target nil (point))))
            (unless (get-text-property pos 'helia-target)
              (put-text-property pos next 'helia-target (cons 'def name)))
            (setq pos next)))))))

(defun helia-view--insert-html (html)
  "Insert HTML rendered with shr, recording helia targets."
  (let ((shr-external-rendering-functions
         (append '((a . helia-view--tag-a) (span . helia-view--tag-span) (div . helia-view--tag-div))
                 shr-external-rendering-functions))
        (start (point)))
    (shr-insert-document
     (with-temp-buffer
       (insert html)
       (libxml-parse-html-region (point-min) (point-max))))
    ;; shr's link keymap would shadow `helia-view-mode-map' (and evil's
    ;; state maps, which rank below `keymap' text properties).
    (remove-list-of-text-properties start (point) '(keymap local-map))))

(defun helia-view--escape (s)
  "Escape S for HTML text and attribute values."
  (replace-regexp-in-string
   "[&<>\"]" (lambda (c) (pcase c ("&" "&amp;") ("<" "&lt;") (">" "&gt;") (_ "&quot;")))
   s t t))

(defun helia-view--listing-html (title rows &optional link)
  "HTML for a listing page: TITLE, the entries referenced by ROWS.
LINK, an entry ID, is shown as a link above the list."
  (let ((refs (delq nil (mapcar #'helia-view--row-ref rows))))
    (concat
     "<h2>" (helia-view--escape title) "</h2>"
     (if link
         (format "<p><a class=\"helia-entry-link\" data-entry=\"%s\">%s</a></p>"
                 (helia-view--escape link) (helia-view--escape link))
       "")
     (format "<p>%d %s</p><ul>" (length refs) (if (= (length refs) 1) "entry" "entries"))
     (mapconcat
      (lambda (ref)
        (format "<li><a class=\"helia-entry-link\" data-entry=\"%s\">%s</a> <code>%s</code></li>"
                (helia-view--escape (car ref))
                (helia-view--escape (or (cdr ref) (car ref)))
                (helia-view--escape (car ref))))
      refs "")
     "</ul>")))

(defun helia-view--row-ref (row)
  "(ID . TITLE) for the first entry reference in query ROW, or nil."
  (when-let* ((id (helia--row-entry-ref row)))
    (let (title)
      (cl-loop for (_k v) on row by #'cddr
               when (and (consp v) (equal (plist-get v :id) id))
               do (setq title (plist-get v :title)))
      (cons id (and (stringp title) title)))))

;;; Pages

(defun helia-view--quote (s)
  "S as a Datalog string literal."
  (concat "\"" (replace-regexp-in-string "[\"\\\\]" "\\\\\\&" s) "\"") )

(defun helia-view--listing (title program &optional link)
  "A listing page: TITLE, the entries PROGRAM finds, and LINK (an entry ID)."
  (list title program link))

(defun helia-view--target-page (target)
  "The page TARGET, a (TYPE . VALUE) cons, leads to, or nil."
  (pcase-let ((`(,type . ,v) target))
    (pcase type
      ('entry (cons 'entry v))
      ('tag (helia-view--listing (format "Tag: %s" v)
                                 (format "?X -: tag ?X %s" (helia-view--quote v))))
      ('author (helia-view--listing (format "Author: %s" v)
                                    (format "?X -: author ?X %s" (helia-view--quote v))
                                    (helia-view--existing-entry v)))
      ('status (helia-view--listing (format "Status: %s" v)
                                    (format "?X -: meta ?X \"status\" %s" (helia-view--quote v))))
      ('kind (helia-view--listing (format "Kind: %s" v)
                                  (format "?X -: kind ?X %s" (helia-view--quote v))))
      ('date (let ((d (helia-view--quote v)))
               (helia-view--listing
                (format "Date: %s" v)
                (format "?X -: date ?X ?D, ?D >= date-add %s 0, ?D < date-add %s 1" d d)))))))

(defun helia-view--existing-entry (id)
  "ID if the project has an entry with that ID, else nil."
  (and (helia--query-run helia-view--root
                         (format "?X -: entry ?X, ?X = %s" (helia-view--quote id)))
       id))

(defun helia-view--render (page)
  "Erase the buffer and show PAGE."
  (let ((inhibit-read-only t))
    (erase-buffer)
    (pcase page
      (`(entry . ,id)
       (helia-view--insert-html (helia--entry-render helia-view--root id))
       (rename-buffer (format "*helia: %s*" id) t))
      (`(,title ,program ,link)
       (helia-view--insert-html
        (helia-view--listing-html title (helia--query-run helia-view--root program) link))
       (rename-buffer (format "*helia: %s*" title) t)))
    (setq helia-view--page page)
    (goto-char (point-min))))

(defun helia-view--go (page)
  "Show PAGE, pushing the current page onto the back history."
  (when helia-view--page
    (push helia-view--page helia-view--back))
  (setq helia-view--forward nil)
  (helia-view--render page))

;;;###autoload
(defun helia-view-entry (root id)
  "Show entry ID of project ROOT in a `helia-view-mode' buffer."
  (let ((buf (if (derived-mode-p 'helia-view-mode)
                 (current-buffer)
               (get-buffer-create (format "*helia: %s*" id)))))
    (with-current-buffer buf
      (unless (derived-mode-p 'helia-view-mode)
        (helia-view-mode))
      (setq helia-view--root root)
      (helia-view--go (cons 'entry id)))
    (pop-to-buffer-same-window buf)))

;;; Commands

(defun helia-view-target-at (pos)
  "The `helia-target' at POS, or (url . URL) for a plain link, or nil."
  (or (get-text-property pos 'helia-target)
      (when-let* ((url (get-text-property pos 'shr-url)))
        (cons 'url url))))

(defun helia-view-dwim ()
  "Follow what is at point: an entry, author, tag, status, kind, date or path."
  (interactive)
  (pcase (helia-view-target-at (point))
    ('nil (user-error "Nothing to follow here"))
    (`(path . ,p) (find-file (expand-file-name p helia-view--root)))
    (`(url . ,url) (browse-url url))
    (`(def . ,_) (helia-view-goto-definition))
    (target (helia-view--go (helia-view--target-page target)))))

(defun helia-view-mouse-dwim (event)
  "Follow what was clicked (EVENT), like `helia-view-dwim'."
  (interactive "e")
  (mouse-set-point event)
  (helia-view-dwim))

(defun helia-view--target-bounds (pos)
  "Start of the target run containing POS, or nil."
  (when (helia-view-target-at pos)
    (let ((start pos))
      (while (and (> start (point-min))
                  (equal (helia-view-target-at (1- start)) (helia-view-target-at pos)))
        (setq start (1- start)))
      start)))

(defun helia-view-next-target (&optional n)
  "Move to the start of the Nth next followable target."
  (interactive "p")
  (let ((n (or n 1)))
    (dotimes (_ (abs n))
      (let ((pos (point)))
        (if (> n 0)
            (progn
              (while (and (< pos (point-max)) (helia-view-target-at pos)
                          (equal (helia-view-target-at pos) (helia-view-target-at (point))))
                (setq pos (1+ pos)))
              (while (and (< pos (point-max)) (not (helia-view-target-at pos)))
                (setq pos (1+ pos))))
          (when-let* ((s (helia-view--target-bounds pos))) (setq pos s))
          (setq pos (max (point-min) (1- pos)))
          (while (and (> pos (point-min)) (not (helia-view-target-at pos)))
            (setq pos (1- pos)))
          (setq pos (or (helia-view--target-bounds pos) pos)))
        (if (helia-view-target-at pos)
            (goto-char pos)
          (user-error "No more targets"))))))

(defun helia-view-previous-target (&optional n)
  "Move to the start of the Nth previous followable target."
  (interactive "p")
  (helia-view-next-target (- (or n 1))))

(defun helia-view-back ()
  "Show the previous page."
  (interactive)
  (unless helia-view--back (user-error "No previous page"))
  (push helia-view--page helia-view--forward)
  (helia-view--render (pop helia-view--back)))

(defun helia-view-forward ()
  "Show the next page."
  (interactive)
  (unless helia-view--forward (user-error "No next page"))
  (push helia-view--page helia-view--back)
  (helia-view--render (pop helia-view--forward)))

(defun helia-view-refresh ()
  "Render the current page again."
  (interactive)
  (let ((pos (point)))
    (helia-view--render helia-view--page)
    (goto-char (min pos (point-max)))))

(defun helia-view--entry-id ()
  "The entry of the current page, or nil for a listing."
  (pcase helia-view--page (`(entry . ,id) id)))

(defun helia-view-edit ()
  "Visit the source of the entry at point, or else of the current page."
  (interactive)
  (let ((id (pcase (helia-view-target-at (point))
              (`(entry . ,id) id)
              (_ (or (helia-view--entry-id) (user-error "Not on an entry"))))))
    (find-file (helia--entry-path helia-view--root id))))

(defun helia-view-goto-definition ()
  "Visit the source of what is at point.
On a definition (in the Definitions footer): its `#let' in the entry's
source.  On an entry link: that entry's source.  Elsewhere: the source of
the current page, like `helia-view-edit'."
  (interactive)
  (pcase (helia-view-target-at (point))
    (`(def . ,name)
     (let ((id (or (helia-view--entry-id) (user-error "Not on an entry page"))))
       (find-file (helia--entry-path helia-view--root id))
       (let ((pos (save-excursion
                    (save-restriction
                      (widen)
                      (goto-char (point-min))
                      (and (re-search-forward (helia--let-regexp name) nil t)
                           (match-beginning 1))))))
         (if pos
             (goto-char pos)
           (message "helia: no `#let %s' in %s" name id)))))
    (_ (helia-view-edit))))

(defun helia-view-backlinks ()
  "List the entries that link to the current entry."
  (interactive)
  (let ((id (or (helia-view--entry-id) (user-error "Not on an entry page"))))
    (helia-view--go (helia-view--listing
                     (format "Backlinks: %s" id)
                     (format "?X -: link ?X %s" (helia-view--quote id))
                     id))))

(defun helia-view-browse ()
  "Open the current entry in a browser, via `helia serve'."
  (interactive)
  (browse-url (helia--preview-url (or (helia-view--entry-id) (user-error "Not on an entry page")))))

;;; Mode

(defvar helia-view-mode-map
  (let ((m (make-sparse-keymap)))
    (set-keymap-parent m special-mode-map)
    (define-key m (kbd "RET") #'helia-view-dwim)
    (define-key m (kbd "C-<return>") #'helia-view-edit)
    (define-key m (kbd "M-.") #'helia-view-goto-definition)
    (define-key m [mouse-2] #'helia-view-mouse-dwim)
    (define-key m (kbd "TAB") #'helia-view-next-target)
    (define-key m (kbd "<backtab>") #'helia-view-previous-target)
    (define-key m (kbd "l") #'helia-view-back)
    (define-key m (kbd "r") #'helia-view-forward)
    (define-key m (kbd "e") #'helia-view-edit)
    (define-key m (kbd "b") #'helia-view-backlinks)
    (define-key m (kbd "o") #'helia-view-browse)
    (define-key m (kbd "g") #'helia-view-refresh)
    m)
  "Keymap for `helia-view-mode'.")

(define-derived-mode helia-view-mode special-mode "Helia-View"
  "Browse rendered helia entries.
RET follows the entry link, author, tag, status, kind, date or
source path at point; on an item of the Definitions footer it goes
to the `#let' in the source, as \\[helia-view-goto-definition] does anywhere.
Listings of entries are pages too, with their own history.

\\{helia-view-mode-map}"
  (setq-local truncate-lines nil)
  (setq-local revert-buffer-function (lambda (&rest _) (helia-view-refresh))))

(defvar evil-motion-state-modes)
(declare-function evil-define-key* "evil-core")

(with-eval-after-load 'evil
  (add-to-list 'evil-motion-state-modes 'helia-view-mode)
  (evil-define-key* '(normal motion) helia-view-mode-map
    (kbd "RET") #'helia-view-dwim
    (kbd "C-<return>") #'helia-view-edit
    (kbd "TAB") #'helia-view-next-target
    (kbd "<backtab>") #'helia-view-previous-target
    (kbd "C-o") #'helia-view-back
    "H" #'helia-view-back
    "L" #'helia-view-forward
    "e" #'helia-view-edit
    "gd" #'helia-view-goto-definition
    "B" #'helia-view-backlinks
    "o" #'helia-view-browse
    "gr" #'helia-view-refresh
    "q" #'quit-window))

(provide 'helia-view)

;;; helia-view.el ends here
