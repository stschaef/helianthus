;;; helia-fill.el --- Paragraph filling for helia-mode -*- lexical-binding: t -*-

;; Copyright (C) 2026 the helia authors
;; SPDX-License-Identifier: 0BSD

;;; Commentary:

;; Makes `auto-fill-mode' and `fill-paragraph' work on the prose of a .hel
;; entry without touching its code.
;;
;; typst-ts-mode 0.12.2 installs `typst-ts-editing-auto-fill-function' as
;; `normal-auto-fill-function'.  It binds the computed fill prefix with
;; `when-let*', so when there is no prefix -- that is, everywhere except
;; inside a list item -- it silently does nothing: auto-fill never wraps a
;; plain paragraph.  `helia-fill-auto-fill-function' replaces it.
;;
;; Filling is restricted to markup: a line may be broken in the entry's
;; top-level prose, a content block (`[...]'), math or a comment, but not
;; inside a string, a raw span or block, or the arguments of a call such
;; as `#helia.meta(...)' -- a break there changes the entry's meaning or
;; stops it compiling.  `helia-fill--context' decides this with a small
;; scanner over typst's modes rather than the tree-sitter parse, because
;; auto-fill runs while the construct around point is still half typed,
;; and the grammar parses that as an ERROR node that says nothing useful.
;; The parse, when there is one, only picks a nearby point to scan from.
;;
;; M-q formats through `helia fmt' (docs/manual/fmt.md): the paragraph at
;; point, or the lines of the active region, are refilled at
;; `helia-fmt-width' with inline math kept whole, and a `#helia.meta(...)'
;; at point is laid out one argument per line.  `helia-fmt-on-save' formats
;; the whole buffer before saving.  When `helia fmt' is unavailable (an
;; older `helia'), M-q falls back to Emacs' filler with the rules below.
;;
;; Auto-fill stays a light local filler that agrees with the formatter: it
;; never breaks inside math, so an inline `$...$' that does not fit moves to
;; the next line whole, and never before a word that would start a list
;; item or heading at the beginning of a line.
;;
;; Paragraph boundaries: headings, fences and lone closing brackets are
;; separators, and `#' lines and list items start a paragraph, so M-q on
;; the prose after a `#helia.meta(...)' block does not pull the block in.
;; In the fallback, M-q with point in code does nothing.

;;; Code:

(require 'seq)
(require 'treesit nil t)

(declare-function treesit-node-first-child-for-pos "treesit.c")
(declare-function treesit-node-start "treesit.c")
(declare-function treesit-parser-list "treesit.c")
(declare-function treesit-parser-language "treesit.c")
(declare-function treesit-parser-root-node "treesit.c")
(declare-function typst-ts-editing-calculate-fill-prefix "typst-ts-editing")

(defvar helia-executable)

(defgroup helia-fmt nil
  "Formatting .hel entries with `helia fmt'."
  :group 'helia)

(defcustom helia-fmt-width 80
  "Line width of `helia fmt', and `fill-column' in `helia-mode'."
  :type 'integer)

(defcustom helia-fmt-on-save nil
  "Non-nil: format a `helia-mode' buffer with `helia fmt' before saving."
  :type 'boolean)

(defconst helia-fill--statement-keywords
  '("let" "set" "show" "import" "include" "if" "for" "while" "return" "context")
  "Keywords after `#' whose code runs to the end of the line.")

(defun helia-fill--typst-parser ()
  "The buffer's typst tree-sitter parser, or nil."
  (and (fboundp 'treesit-parser-list)
       (seq-find (lambda (p) (eq (treesit-parser-language p) 'typst))
                 (treesit-parser-list))))

(defun helia-fill--scan-start (pos)
  "A position before POS known to be in top-level markup."
  (let* ((parser (helia-fill--typst-parser))
         (child (and parser
                     (treesit-node-first-child-for-pos
                      (treesit-parser-root-node parser) pos))))
    (cond ((null parser) (point-min))
          ((or (null child) (> (treesit-node-start child) pos)) pos)
          ;; A `#let' or `#helia.meta(...)' node starts after its `#'.
          (t (let ((start (treesit-node-start child)))
               (if (eq (char-before start) ?#) (1- start) start))))))

(defun helia-fill--context (pos)
  "The typst mode in force at POS: a symbol at the top of the scan stack.
One of `markup', `content' (in `[...]'), `expr' (just after `#name'),
`math', `comment', or one of the code modes `paren', `brace', `line'
\(a `#let'-style statement), `string', `raw'."
  (let ((stack (list 'markup))
        (i (helia-fill--scan-start pos))
        raw-fence)
    (save-excursion
      (while (< i pos)
        (goto-char i)
        (let ((c (char-after i))
              (next (char-after (1+ i))))
          (pcase (car stack)
            ((or 'markup 'content)
             (cond
              ((eq c ?\\) (setq i (+ i 2)))
              ((and (eq c ?/) (eq next ?/) (not (eq (char-before i) ?:)))
               (push 'comment stack) (setq i (+ i 2)))
              ((and (eq c ?/) (eq next ?*)) (push 'block-comment stack) (setq i (+ i 2)))
              ((eq c ?`)
               (let ((n (- (progn (skip-chars-forward "`") (point)) i)))
                 (unless (= n 2)          ; `` is an empty raw span
                   (setq raw-fence (make-string n ?`))
                   (push 'raw stack))
                 (setq i (+ i n))))
              ((eq c ?$) (push 'math stack) (setq i (1+ i)))
              ((and (eq c ?#) next (or (memq next '(?\( ?\[ ?{ ?_))
                                         (eq (char-syntax next) ?w)))
               (goto-char (1+ i))
               (skip-chars-forward "[:alnum:]_-")
               (push (if (member (buffer-substring (1+ i) (point))
                                 helia-fill--statement-keywords)
                         'line 'expr)
                     stack)
               (setq i (point)))
              ((and (eq c ?\]) (eq (car stack) 'content)) (pop stack) (setq i (1+ i)))
              (t (setq i (1+ i)))))
            ('expr
             (cond ((eq c ?\() (push 'paren stack) (setq i (1+ i)))
                   ((eq c ?\[) (push 'content stack) (setq i (1+ i)))
                   ((eq c ?{) (push 'brace stack) (setq i (1+ i)))
                   ((and (eq c ?.) next (eq (char-syntax next) ?w))
                    (goto-char (1+ i)) (skip-chars-forward "[:alnum:]_-")
                    (setq i (point)))
                   (t (pop stack))))      ; the expression ended; rescan C
            ((or 'paren 'brace 'line)
             (cond ((eq c ?\") (push 'string stack) (setq i (1+ i)))
                   ((and (eq c ?/) (eq next ?/)) (push 'comment stack) (setq i (+ i 2)))
                   ((and (eq c ?/) (eq next ?*)) (push 'block-comment stack) (setq i (+ i 2)))
                   ((eq c ?\() (push 'paren stack) (setq i (1+ i)))
                   ((eq c ?{) (push 'brace stack) (setq i (1+ i)))
                   ((eq c ?\[) (push 'content stack) (setq i (1+ i)))
                   ((eq c ?$) (push 'math stack) (setq i (1+ i)))
                   ((or (and (eq c ?\)) (eq (car stack) 'paren))
                        (and (eq c ?}) (eq (car stack) 'brace))
                        (and (eq c ?\n) (eq (car stack) 'line)))
                    (pop stack) (setq i (1+ i)))
                   (t (setq i (1+ i)))))
            ('string
             (cond ((eq c ?\\) (setq i (+ i 2)))
                   ((eq c ?\") (pop stack) (setq i (1+ i)))
                   (t (setq i (1+ i)))))
            ('raw
             (if (and (eq c ?`) (looking-at-p (regexp-quote raw-fence)))
                 (progn (pop stack) (setq i (+ i (length raw-fence))))
               (setq i (1+ i))))
            ('math
             (cond ((eq c ?\\) (setq i (+ i 2)))
                   ((eq c ?$) (pop stack) (setq i (1+ i)))
                   (t (setq i (1+ i)))))
            ('comment
             (when (eq c ?\n) (pop stack))
             (setq i (1+ i)))
            ('block-comment
             (if (and (eq c ?*) (eq next ?/))
                 (progn (pop stack) (setq i (+ i 2)))
               (setq i (1+ i))))))))
    (if (eq (car stack) 'block-comment) 'comment (car stack))))

(defun helia-fill--prose-p (pos)
  "Non-nil if a line break at POS would fall in markup, not code."
  (memq (helia-fill--context pos) '(markup content expr math comment)))

(defun helia-fill--heading-line-p ()
  "Non-nil if point is on a heading line."
  (save-excursion (beginning-of-line) (looking-at-p "[ \t]*=+ ")))

(defun helia-fill-nobreak-p ()
  "`fill-nobreak-predicate' entry: refuse to break inside code or math,
or before a word that would read as a list marker or heading."
  (or (not (memq (helia-fill--context (point)) '(markup content expr comment)))
      (save-excursion
        (skip-chars-forward " \t")
        (looking-at-p "\\(?:[-+/]\\|=+\\|[0-9]+\\.\\)\\(?:[ \t]\\|$\\)"))))

(defun helia-fill-auto-fill-function ()
  "`normal-auto-fill-function' for `helia-mode'.
Like `do-auto-fill', but only in prose, and with typst-ts-mode's
list-item fill prefix when it computes one."
  (when (and (> (current-column) (current-fill-column))
             (not (helia-fill--heading-line-p))
             (helia-fill--prose-p (point)))
    (let* ((prefix (and (fboundp 'typst-ts-editing-calculate-fill-prefix)
                        (helia-fill--typst-parser)
                        (typst-ts-editing-calculate-fill-prefix)))
           (fill-prefix (or prefix fill-prefix))
           (adaptive-fill-mode (and adaptive-fill-mode (null prefix))))
      (do-auto-fill))))

(defconst helia-fill--paragraph-separate
  (concat "[ \t\f]*$"                   ; blank
          "\\|[ \t]*=+ "               ; heading: one line, never joined
          "\\|[ \t]*```"               ; raw block fence
          "\\|[ \t]*\\$[ \t]*$"       ; display-math delimiter on its own line
          "\\|[ \t]*[])}][ \t]*$")     ; closing bracket on its own line
  "Lines that separate paragraphs and are never filled.")

(defconst helia-fill--paragraph-start
  (concat helia-fill--paragraph-separate
          "\\|[ \t]*#"                 ; code line: #let, #helia.meta(...), #definition[
          "\\|[ \t]*\\(?:[-+/]\\|[0-9]+\\.\\) ") ; list, term and enum items
  "Lines that begin a paragraph, and fill with the lines after them.")

(defun helia-fmt--run (&rest args)
  "Replace the buffer by its `helia fmt --stdin ARGS' output.
Non-nil on success; nil, with the buffer untouched, when `helia fmt'
fails or is missing."
  (save-restriction
    (widen)
    (let ((out (generate-new-buffer " *helia-fmt*"))
          (coding-system-for-read 'utf-8-unix)
          (coding-system-for-write 'utf-8-unix))
      (unwind-protect
          (when (eql 0 (condition-case nil
                           (apply #'call-process-region (point-min) (point-max)
                                  (or (bound-and-true-p helia-executable) "helia")
                                  nil (list out nil) nil
                                  "fmt" "--stdin" "--width"
                                  (number-to-string (current-fill-column))
                                  args)
                         (error nil)))
            (unless (let ((case-fold-search nil))
                      (zerop (compare-buffer-substrings nil nil nil out nil nil)))
              (replace-buffer-contents out 1))
            t)
        (kill-buffer out)))))

(defun helia-fmt-lines (beg end)
  "Format the lines from BEG to END with `helia fmt': refill the
paragraphs they meet, lay out a `#helia.meta(...)' among them."
  (interactive "r")
  (save-restriction
    (widen)
    (helia-fmt--run "--lines" (format "%d:%d" (line-number-at-pos beg t)
                                      (line-number-at-pos end t)))))

(defun helia-fmt-buffer ()
  "Format the buffer with `helia fmt'."
  (interactive)
  (unless (helia-fmt--run)
    (user-error "helia fmt failed (syntax errors, or no `helia fmt')")))

(defun helia-fmt-before-save ()
  "Format the buffer when `helia-fmt-on-save' is set."
  (when helia-fmt-on-save
    (helia-fmt--run)))

(defun helia-fill-paragraph-function (&optional _justify)
  "`fill-paragraph-function' for `helia-mode': `helia fmt' the paragraph.
Falls back, when `helia fmt' is unavailable, to leaving code alone
\(t: handled, nothing done) and letting `fill-paragraph' fill prose (nil)."
  (or (helia-fmt-lines (point) (point))
      (not (helia-fill--prose-p (point)))))

(defun helia-fill-paragraph (&optional justify)
  "Fill the paragraph at point, or the lines of the active region,
through `helia fmt'.  JUSTIFY as for `fill-paragraph'."
  (interactive (list (and current-prefix-arg 'full)))
  (if (and (use-region-p) (helia-fmt-lines (region-beginning) (region-end)))
      (deactivate-mark)
    (fill-paragraph justify t)))

(defun helia-fill-setup ()
  "Install helia's fill settings in the current buffer."
  (setq-local normal-auto-fill-function #'helia-fill-auto-fill-function)
  ;; If auto-fill-mode came on before this ran (e.g. from a hook), repoint it.
  (when auto-fill-function
    (setq auto-fill-function #'helia-fill-auto-fill-function))
  (add-hook 'fill-nobreak-predicate #'helia-fill-nobreak-p nil t)
  (setq-local fill-paragraph-function #'helia-fill-paragraph-function)
  (setq-local paragraph-separate helia-fill--paragraph-separate)
  (setq-local paragraph-start helia-fill--paragraph-start)
  (setq-local fill-column helia-fmt-width)
  (add-hook 'before-save-hook #'helia-fmt-before-save nil t))

(provide 'helia-fill)

;;; helia-fill.el ends here
