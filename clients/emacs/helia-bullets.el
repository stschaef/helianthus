;;; helia-bullets.el --- org-superstar-style bullets and folding for helia-mode -*- lexical-binding: t -*-

;; Copyright (C) 2026 the helia authors
;; SPDX-License-Identifier: 0BSD

;; Author: helia authors
;; Version: 0.1.0
;; Package-Requires: ((emacs "28.1"))
;; Keywords: languages, tools, outlines
;; URL: https://example.invalid/helia

;;; Commentary:

;; Displays typst heading markers (`=', `==', `===', ... at the start of a
;; line) as org-superstar-style bullet glyphs, one per nesting level, and
;; adds `outline-minor-mode' folding on top of them (and, optionally,
;; `#helia.transclude'/`#include' lines), with Org-like TAB/S-TAB cycling.
;;
;; The decoration is display-only: it never edits the buffer.  Each run of
;; `=' characters gets a buffer-local `display' text property (set by a
;; font-lock keyword, so it stays correct as the buffer changes and is
;; trivially undone by disabling the mode); the heading text itself is left
;; alone, so it keeps whatever face the major mode (or helia-mode's fallback
;; font-lock rules) gives it.
;;
;; `helia-bullets-mode' is a minor mode, on by default in `helia-mode' (see the
;; `helia-mode-hook' entry added by helia.el); `M-x helia-bullets-mode' toggles it in
;; any buffer, e.g. to compare against the raw source.

;;; Code:

(require 'outline)

(defgroup helia-bullets nil
  "org-superstar-style heading bullets and folding for `helia-mode'."
  :group 'helia
  :prefix "helia-bullets-")

;;; Configuration

(defcustom helia-bullets-list '("◉" "○" "✸" "✹" "◆" "▸")
  "Bullet glyphs, one per heading level, cycling past the end.
Level 1 (a single `=') uses the first glyph, level 2 (`==') the
second, and so on; level N (for N past the length of this list)
uses element ((N - 1) mod (length helia-bullets-list)).  Matches the
default `--helia-bullet-N' set in the rendered theme
\(base/theme/theme.css\)."
  :type '(repeat string)
  :group 'helia-bullets)

(defcustom helia-hide-heading-markers t
  "Whether to hide the literal `=' characters behind a bullet glyph.
When nil, `helia-bullets-mode' still enables outline folding and
cycling, but leaves the heading markers as plain text."
  :type 'boolean
  :group 'helia-bullets)

(defcustom helia-bullets-fold-transclusions t
  "Whether `helia-bullets-mode' also treats transclusion lines as foldable.
When non-nil, lines starting with `#helia.transclude' or
`#include' are additional `outline-regexp' matches, so they can
be individually folded/cycled like a (leaf) heading, without
taking part in the heading level hierarchy."
  :type 'boolean
  :group 'helia-bullets)

(defface helia-bullets-face
  '((t :inherit font-lock-function-name-face))
  "Face used for the bullet glyph that replaces a heading marker."
  :group 'helia-bullets)

;;; Heading marker matching

(defconst helia-bullets--heading-regexp "^\\(=+\\)\\(?:[ \t]+\\)"
  "Matches a typst heading marker at the start of a line.
Group 1 is the run of `=' characters (the part that gets hidden
behind a bullet); typst itself requires at least one space after
it, which is left alone.")

(defconst helia-bullets--transclusion-regexp
  "^#\\(?:\\(?:helia\\|forest\\)\\.transclude\\|include\\)\\_>"
  "Matches a `#helia.transclude(...)' or `#include \"...\"' line.
`#forest.transclude(...)', the deprecated spelling, matches too.")

(defun helia-bullets--outline-regexp ()
  "Return the `outline-regexp' to use, honoring `helia-bullets-fold-transclusions'."
  (if helia-bullets-fold-transclusions
      (concat "\\(?:" helia-bullets--heading-regexp "\\)\\|\\(?:" helia-bullets--transclusion-regexp "\\)")
    helia-bullets--heading-regexp))

(defun helia-bullets--glyph (level)
  "Return the bullet glyph for heading LEVEL (a positive integer)."
  (let* ((glyphs (or helia-bullets-list '("*")))
         (n (length glyphs)))
    (nth (mod (1- level) n) glyphs)))

;;; outline-level

(defun helia-bullets-outline-level ()
  "`outline-level' function for helia-mode: count leading `=' characters.
A `#helia.transclude'/`#include' line (when
`helia-bullets-fold-transclusions' is enabled) is not part of the
heading hierarchy; it gets a level deep enough to always nest
under whatever real heading precedes it."
  (save-excursion
    (beginning-of-line)
    (if (looking-at "=+")
        (- (match-end 0) (match-beginning 0))
      1000)))

;;; Font-lock decoration

(defun helia-bullets--matcher (limit)
  "Font-lock MATCHER: find the next heading marker up to LIMIT."
  (re-search-forward helia-bullets--heading-regexp limit t))

(defun helia-bullets--decorate ()
  "Font-lock action for a heading-marker match: set/clear the display glyph.
Always records the heading level as the `helia-bullets-level' text
property (useful for tests and for other tools), independent of
`helia-hide-heading-markers'."
  (let* ((beg (match-beginning 1))
         (end (match-end 1))
         (level (- end beg)))
    (put-text-property beg end 'helia-bullets-level level)
    (if helia-hide-heading-markers
        (put-text-property beg end 'display
                            (propertize (helia-bullets--glyph level) 'face 'helia-bullets-face))
      (remove-text-properties beg end '(display nil)))
    nil))

(defconst helia-bullets--font-lock-keywords
  '((helia-bullets--matcher (0 (helia-bullets--decorate))))
  "Font-lock keywords installing the heading-marker `display' property.")

(defun helia-bullets--clear-properties ()
  "Remove `display'/`helia-bullets-level' properties from every heading marker."
  (save-excursion
    (save-restriction
      (widen)
      (goto-char (point-min))
      (with-silent-modifications
        (while (re-search-forward helia-bullets--heading-regexp nil t)
          (remove-text-properties (match-beginning 1) (match-end 1)
                                   '(display nil helia-bullets-level nil)))))))

;;; TAB / S-TAB cycling (Org-style)

(defun helia-bullets--on-heading-p ()
  "Return non-nil if point is on a heading line."
  (save-excursion (beginning-of-line) (looking-at "=+[ \t]")))

(defun helia-bullets--basic-cycle ()
  "Fallback 2-stage TAB cycle for Emacs versions without `outline-cycle'."
  (save-excursion
    (outline-back-to-heading t)
    (cond
     ((not (outline-invisible-p (line-end-position)))
      (if (save-excursion (outline-end-of-heading) (outline-invisible-p))
          (outline-show-children)
        (outline-hide-subtree)))
     (t (outline-show-subtree)))))

;;;###autoload
(defun helia-bullets-tab-cycle ()
  "Cycle the fold state of the heading at point, Org-`TAB'-style.
Off a heading line, fall back to `indent-for-tab-command' (in Evil's
normal and motion states, to `evil-jump-forward', which `TAB' is there)."
  (interactive)
  (cond
   ((not (helia-bullets--on-heading-p))
    (call-interactively
     (if (and (bound-and-true-p evil-local-mode)
              (memq (bound-and-true-p evil-state) '(normal motion))
              (fboundp 'evil-jump-forward))
         #'evil-jump-forward
       #'indent-for-tab-command)))
   ((fboundp 'outline-cycle) (outline-cycle))
   (t (helia-bullets--basic-cycle))))

;;;###autoload
(defun helia-bullets-shifttab-cycle ()
  "Cycle the fold state of the whole buffer, Org-`S-TAB'-style."
  (interactive)
  (cond
   ((fboundp 'outline-cycle-buffer) (outline-cycle-buffer))
   ((bound-and-true-p outline-minor-mode)
    (if (bound-and-true-p helia-bullets--buffer-folded)
        (progn (outline-show-all) (setq-local helia-bullets--buffer-folded nil))
      (outline-hide-body)
      (setq-local helia-bullets--buffer-folded t)))))

(defvar-local helia-bullets--buffer-folded nil
  "Whether `helia-bullets-shifttab-cycle' last folded the whole buffer.
Only used on Emacs < 28, where `outline-cycle-buffer' is absent.")

;;; Promoting and demoting

(defun helia-bullets--shift (delta subtree)
  "Change the level of the heading at point by DELTA.
With SUBTREE non-nil, the headings of its section move with it."
  (unless (helia-bullets--on-heading-p)
    (user-error "Not on a heading"))
  (save-excursion
    (beginning-of-line)
    (let* ((level (skip-chars-forward "="))
           (start (line-beginning-position))
           (end (copy-marker
                 (if (not subtree)
                     (line-end-position)
                   (forward-line 1)
                   (while (and (not (eobp))
                               (not (and (looking-at "\\(=+\\)[ \t]")
                                         (<= (- (match-end 1) (match-beginning 1)) level))))
                     (forward-line 1))
                   (point))))
           (lowest level))
      (goto-char start)
      (while (re-search-forward helia-bullets--heading-regexp end t)
        (setq lowest (min lowest (- (match-end 1) (match-beginning 1)))))
      (when (< (+ lowest delta) 1)
        (user-error "Already at the top level"))
      (goto-char start)
      (while (re-search-forward helia-bullets--heading-regexp end t)
        (save-excursion
          (goto-char (match-beginning 1))
          (if (> delta 0)
              (insert (make-string delta ?=))
            (delete-char (- delta)))))
      (set-marker end nil))))

;;;###autoload
(defun helia-bullets-promote ()
  "Promote the heading at point one level (`==' to `='), Org-`M-<left>'-style."
  (interactive)
  (helia-bullets--shift -1 nil))

;;;###autoload
(defun helia-bullets-demote ()
  "Demote the heading at point one level (`=' to `=='), Org-`M-<right>'-style."
  (interactive)
  (helia-bullets--shift 1 nil))

;;;###autoload
(defun helia-bullets-promote-subtree ()
  "Promote the heading at point and every heading of its section one level."
  (interactive)
  (helia-bullets--shift -1 t))

;;;###autoload
(defun helia-bullets-demote-subtree ()
  "Demote the heading at point and every heading of its section one level."
  (interactive)
  (helia-bullets--shift 1 t))

(defun helia-bullets--on-heading (command)
  "A key binding that is COMMAND on a heading line and unbound elsewhere."
  `(menu-item "" ,command :filter ,(lambda (cmd) (and (helia-bullets--on-heading-p) cmd))))

(defvar helia-bullets-mode-map
  (let ((m (make-sparse-keymap)))
    (define-key m (kbd "TAB") #'helia-bullets-tab-cycle)
    (define-key m (kbd "<backtab>") #'helia-bullets-shifttab-cycle)
    (define-key m (kbd "S-TAB") #'helia-bullets-shifttab-cycle)
    ;; Only on a heading line, so the keys keep their usual meaning in text.
    (define-key m (kbd "M-<left>") (helia-bullets--on-heading #'helia-bullets-promote))
    (define-key m (kbd "M-<right>") (helia-bullets--on-heading #'helia-bullets-demote))
    (define-key m (kbd "M-S-<left>") (helia-bullets--on-heading #'helia-bullets-promote-subtree))
    (define-key m (kbd "M-S-<right>") (helia-bullets--on-heading #'helia-bullets-demote-subtree))
    m)
  "Keymap for `helia-bullets-mode'.")

;; Evil's normal and motion states bind `TAB' (`C-i') to `evil-jump-forward'
;; above every minor-mode map, so the cycling keys are bound in those states too.
(declare-function evil-define-key* "ext:evil-core")
(declare-function evil-normalize-keymaps "ext:evil-core")
(with-eval-after-load 'evil
  (evil-define-key* '(normal motion) helia-bullets-mode-map
    (kbd "TAB") #'helia-bullets-tab-cycle
    (kbd "<tab>") #'helia-bullets-tab-cycle
    (kbd "<backtab>") #'helia-bullets-shifttab-cycle))

;;; Minor mode

(defvar-local helia-bullets--outline-was-active nil
  "Whether `outline-minor-mode' was on before `helia-bullets-mode' enabled it.
So disabling `helia-bullets-mode' only turns outline back off if it
turned it on in the first place.")

(defun helia-bullets--enable ()
  "Turn on bullets, folding and cycling in the current buffer."
  (setq-local helia-bullets--outline-was-active (bound-and-true-p outline-minor-mode))
  (setq-local outline-regexp (helia-bullets--outline-regexp))
  (setq-local outline-level #'helia-bullets-outline-level)
  (unless helia-bullets--outline-was-active
    (outline-minor-mode 1))
  (when (fboundp 'evil-normalize-keymaps)
    (evil-normalize-keymaps))
  (font-lock-add-keywords nil helia-bullets--font-lock-keywords 'append)
  (font-lock-flush)
  (when font-lock-mode (font-lock-ensure)))

(defun helia-bullets--disable ()
  "Turn off bullets, folding and cycling in the current buffer."
  (font-lock-remove-keywords nil helia-bullets--font-lock-keywords)
  (helia-bullets--clear-properties)
  (unless helia-bullets--outline-was-active
    (when (bound-and-true-p outline-minor-mode)
      (ignore-errors (outline-show-all))
      (outline-minor-mode -1)))
  (font-lock-flush)
  (when font-lock-mode (font-lock-ensure)))

;;;###autoload
(define-minor-mode helia-bullets-mode
  "Toggle org-superstar-style bullets and outline folding for helia headings.

Displays each typst heading marker (`=', `==', ...) as a bullet
glyph from `helia-bullets-list' (level-dependent, cycling), via a
`display' text property that leaves the buffer's actual text
untouched.  Also turns on `outline-minor-mode' with
`helia-bullets-outline-level', and binds `TAB'/`S-TAB' to Org-style
fold cycling (`outline-cycle'/`outline-cycle-buffer' on Emacs 28+,
a simple two-stage fallback otherwise)."
  :group 'helia-bullets
  :lighter " ⁘"
  :keymap helia-bullets-mode-map
  (if helia-bullets-mode
      (helia-bullets--enable)
    (helia-bullets--disable)))

(provide 'helia-bullets)

;;; helia-bullets.el ends here
