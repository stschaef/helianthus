;;; helia-preview-test.el --- Tests for helia-preview.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-preview-test.el \
;;     -f ert-run-tests-batch-and-exit
;;
;; The end-to-end tests start a real `helia daemon' on a temp copy of
;; fixtures/minimal.  They use $HELIA_BIN, else target/preview/debug/helia, else
;; target/debug/helia under the repository (build it with
;; `cargo build -p helia-cli'), and are skipped when none exists.  Set
;; HELIA_PREVIEW_BENCH=1 to also run the (printed, not asserted) benchmark.

;;; Commentary:

;; Covers: UTF-8 byte offset <-> position mapping with non-ASCII text,
;; image ascent from the baseline, overlay creation and removal on edit,
;; error and pending overlays, splices of the fragment list, edit tracking
;; in bytes, the persistent cache, and end-to-end previews against a real
;; daemon (whole buffer, auto mode with incremental edits, non-ASCII
;; edits) and through the CLI fallback.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia-preview)

(defconst helia-preview-test--repo
  (expand-file-name "../../.." (file-name-directory (or load-file-name buffer-file-name)))
  "The repository root.")

(defconst helia-preview-test--svg
  "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 10\" width=\"20\" height=\"10\"><path fill=\"#112233\" d=\"M0 0h20v10H0z\"/></svg>"
  "A small valid SVG.")

(defun helia-preview-test--item (start end &rest props)
  "A response fragment from START to END (byte offsets) with PROPS."
  (append (list :start start :end end :kind "math"
                :hash (or (plist-get props :hash) (format "h%d-%d" start end)))
          (unless (plist-member props :error)
            (list :svg helia-preview-test--svg :width 20 :height 10 :baseline 2))
          props))

(defun helia-preview-test--byte-of (s sub)
  "0-based UTF-8 byte offset of SUB in string S."
  (string-bytes (substring s 0 (string-search sub s))))

(defmacro helia-preview-test--with-buffer (text &rest body)
  "Run BODY in a temp buffer containing TEXT, with a clean cache."
  (declare (indent 1))
  `(let ((helia-preview--cache (make-hash-table :test 'equal))
         (helia-preview--cache-order nil)
         (helia-preview-cache-directory nil))
     (with-temp-buffer
       (insert ,text)
       ,@body)))

;;; Offsets

(ert-deftest helia-preview-test-byte-offsets-non-ascii ()
  (let ((text "Ünïcødé ∑ 日本語 $x$ and $ y $ 🙂 $z$\n"))
    (helia-preview-test--with-buffer text
      (dolist (sub '("$x$" "$ y $" "$z$"))
        (let* ((b (helia-preview-test--byte-of text sub))
               (pos (helia-preview--pos b)))
          (should (equal (buffer-substring pos (+ pos (length sub))) sub))
          (should (= (helia-preview--byte pos) b))
          ;; End offsets map to the position after the fragment.
          (should (= (helia-preview--pos (+ b (string-bytes sub))) (+ pos (length sub)))))))))

(ert-deftest helia-preview-test-byte-offsets-narrowed ()
  (helia-preview-test--with-buffer "é\nab $x$"
    (narrow-to-region 4 (point-max))
    (let ((b (helia-preview-test--byte-of "é\nab $x$" "$x$")))
      (should (equal (buffer-substring (helia-preview--pos b) (+ 3 (helia-preview--pos b))) "$x$")))))

;;; Ascent

(ert-deftest helia-preview-test-ascent ()
  (should (= (helia-preview--ascent 20 5) 75))
  (should (= (helia-preview--ascent 10.0 0) 100))
  (should (= (helia-preview--ascent 10 12) 0))
  (should (= (helia-preview--ascent 16 4.2) 74))
  (should (eq (helia-preview--ascent 20 nil) 'center))
  (should (eq (helia-preview--ascent 0 1) 'center)))

(ert-deftest helia-preview-test-image-spec ()
  (helia-preview-test--with-buffer "a $x$ b"
    (let* ((ov (helia-preview--make (helia-preview-test--item 2 5) nil))
           (img (overlay-get ov 'display)))
      (should (eq (car img) 'image))
      (should (eq (plist-get (cdr img) :type) 'svg))
      (should (= (plist-get (cdr img) :ascent) 80))
      (should (equal (plist-get (cdr img) :scale) 1.0))
      (should (equal (overlay-get ov 'help-echo) "$x$"))
      (when (and (image-type-available-p 'svg) (display-graphic-p))
        (should (consp (image-size img t)))))))

;;; Overlays and edits

(ert-deftest helia-preview-test-overlay-removed-on-edit-inside ()
  (helia-preview-test--with-buffer "a $x$ b $y$"
    (let ((o1 (helia-preview--make (helia-preview-test--item 2 5) nil))
          (o2 (helia-preview--make (helia-preview-test--item 8 11) nil)))
      (should (overlay-buffer o1))
      ;; Typing just before or after a fragment keeps it.
      (goto-char 3) (insert "Q")
      (goto-char (overlay-end o1)) (insert "R")
      (should (overlay-buffer o1))
      (should (equal (buffer-substring (overlay-start o1) (overlay-end o1)) "$x$"))
      ;; Editing inside removes it (as org does); the other stays.
      (goto-char (1+ (overlay-start o1))) (insert "2")
      (should-not (overlay-buffer o1))
      (should (overlay-buffer o2))
      ;; Deleting a fragment's text removes its overlay too.
      (delete-region (overlay-start o2) (overlay-end o2))
      (should-not (overlay-buffer o2)))))

(ert-deftest helia-preview-test-error-and-pending-overlays ()
  (helia-preview-test--with-buffer "a $frac($ b #tikz(`x`)"
    (let ((err (helia-preview--make (helia-preview-test--item 2 9 :error "unclosed delimiter") nil))
          (pend (helia-preview--make (list :start 12 :end 22 :kind "extern" :hash "p" :pending t) nil)))
      (should (null (overlay-get err 'display)))
      (should (eq (overlay-get err 'face) 'helia-preview-error))
      (should (string-match-p "unclosed delimiter" (overlay-get err 'help-echo)))
      (should (equal (overlay-get err 'helia-preview-error) "unclosed delimiter"))
      (should (eq (overlay-get pend 'face) 'helia-preview-pending))
      (should (null (overlay-get pend 'display)))
      ;; A later success replaces the error face with an image.
      (helia-preview--fill err "ok" (list :svg helia-preview-test--svg :height 10))
      (should (null (overlay-get err 'face)))
      (should (eq (car (overlay-get err 'display)) 'image)))))

(ert-deftest helia-preview-test-apply-full-and-splice ()
  (helia-preview-test--with-buffer "$a$ $b$ $c$"
    (helia-preview--apply (list :version 1 :fragments (list (helia-preview-test--item 0 3)
                                                         (helia-preview-test--item 4 7)
                                                         (helia-preview-test--item 8 11)))
                       'full nil)
    (should (= (length helia-preview--ovs) 3))
    (should (= helia-preview--list-version 1))
    (let ((first (aref helia-preview--ovs 0)) (last (aref helia-preview--ovs 2)))
      ;; Replace the middle fragment only.
      (helia-preview--apply (list :version 2 :splice '(1 1)
                               :fragments (list (helia-preview-test--item 4 7 :hash "new")))
                         'edits nil)
      (should (= (length helia-preview--ovs) 3))
      (should (eq (aref helia-preview--ovs 0) first))
      (should (eq (aref helia-preview--ovs 2) last))
      (should (equal (overlay-get (aref helia-preview--ovs 1) 'helia-preview-hash) "new"))
      (should (= (length (helia-preview--overlays)) 3))
      ;; A full list reusing ranges keeps overlays whose hash is unchanged.
      (helia-preview--apply (list :version 3 :fragments (list (helia-preview-test--item 0 3)
                                                           (helia-preview-test--item 8 11 :hash "c2")))
                         'full nil)
      (should (eq (aref helia-preview--ovs 0) first))
      (should (= (length (helia-preview--overlays)) 2))
      (should (equal (overlay-get (aref helia-preview--ovs 1) 'helia-preview-hash) "c2")))))

(ert-deftest helia-preview-test-deferred-then-streamed ()
  (helia-preview-test--with-buffer "$a$"
    (setq helia-preview--key "test-key")
    (puthash "test-key" (current-buffer) helia-preview--buffers)
    (unwind-protect
        (progn
          (helia-preview--apply (list :version 1 :fragments (list (list :start 0 :end 3 :kind "math" :hash "d" :deferred t)))
                             'full nil)
          (should helia-preview--streaming)
          (should (null (overlay-get (aref helia-preview--ovs 0) 'display)))
          (helia-preview--on-notification nil "render.fragments.progress"
                                       (list :buffer "test-key" :version 1 :done t
                                             :items (list (list :hash "d" :svg helia-preview-test--svg :height 10))))
          (should-not helia-preview--streaming)
          (should (eq (car (overlay-get (aref helia-preview--ovs 0) 'display)) 'image)))
      (remhash "test-key" helia-preview--buffers))))

(ert-deftest helia-preview-test-edit-tracking-in-bytes ()
  (helia-preview-test--with-buffer "héllo $x$ wörld\n日本 $ y $\n"
    (let ((old (encode-coding-string (buffer-string) 'utf-8)))
      (setq helia-preview--synced t)
      (add-hook 'before-change-functions #'helia-preview--before-change nil t)
      (add-hook 'after-change-functions #'helia-preview--after-change nil t)
      (cl-letf (((symbol-function 'helia-preview--schedule) #'ignore))
        (goto-char 3) (insert "∑∑")
        (goto-char (point-max)) (insert "tail é")
        (goto-char (point-min)) (search-forward "wörld") (replace-match "welt")
        (goto-char (point-min)) (search-forward "日本") (delete-region (match-beginning 0) (match-end 0))
        (goto-char (point-min)) (insert "Ω"))
      ;; Replaying the recorded edits on the old UTF-8 bytes gives the new text.
      (let ((bytes old))
        (dolist (e (reverse helia-preview--edits))
          (setq bytes (concat (substring bytes 0 (plist-get e :start))
                              (encode-coding-string (plist-get e :text) 'utf-8)
                              (substring bytes (plist-get e :end)))))
        (should helia-preview--synced)
        (should (equal (decode-coding-string bytes 'utf-8) (buffer-string)))))))

(ert-deftest helia-preview-test-persistent-cache ()
  (let* ((dir (make-temp-file "helia-preview-cache-" t))
         (helia-preview--cache (make-hash-table :test 'equal))
         (helia-preview--cache-order nil)
         (helia-preview--disk-index (make-hash-table :test 'equal)))
    (unwind-protect
        (progn
          (helia-preview--cache-put "abc" (list :svg helia-preview-test--svg :height 10 :baseline 2) dir)
          (should (file-exists-p (expand-file-name "abc.eld" dir)))
          ;; A new session: memory empty, the disk index lists the hash.
          (clrhash helia-preview--cache)
          (clrhash helia-preview--disk-index)
          (should (equal (helia-preview--have dir) ["abc"]))
          (let ((d (helia-preview--cache-get "abc" dir)))
            (should (equal (plist-get d :svg) helia-preview-test--svg))
            (should (= (plist-get d :baseline) 2))))
      (delete-directory dir t))))

(ert-deftest helia-preview-test-cache-eviction ()
  (let ((helia-preview--cache (make-hash-table :test 'equal))
        (helia-preview--cache-order nil)
        (helia-preview-cache-size 10))
    (dotimes (i 25) (helia-preview--cache-put (format "h%d" i) (list :svg "x")))
    (should (<= (hash-table-count helia-preview--cache) 10))
    (should (gethash "h24" helia-preview--cache))
    (should-not (gethash "h0" helia-preview--cache))))

;;; End to end

(defun helia-preview-test--binary ()
  "The helia binary to test with, or nil."
  (seq-find #'file-executable-p
            (delq nil (list (getenv "HELIA_BIN")
                            (expand-file-name "target/preview/debug/helia" helia-preview-test--repo)
                            (expand-file-name "target/debug/helia" helia-preview-test--repo)))))

(defun helia-preview-test--temp-project ()
  "A temp copy of fixtures/minimal; return its root (with a trailing slash)."
  (let ((dir (make-temp-file "helia-preview-e2e-" t)))
    (copy-directory (expand-file-name "fixtures/minimal" helia-preview-test--repo) dir nil t t)
    (file-name-as-directory dir)))

(defmacro helia-preview-test--with-daemon (root-var &rest body)
  "Start `helia daemon' on a temp project bound to ROOT-VAR around BODY."
  (declare (indent 1))
  `(let* ((bin (or (helia-preview-test--binary) (ert-skip "no helia binary (cargo build -p helia-cli)")))
          (,root-var (helia-preview-test--temp-project))
          (sock (expand-file-name ".helia/daemon.sock" ,root-var))
          (proc (let ((default-directory ,root-var))
                  (make-process :name "helia-daemon-test" :buffer (get-buffer-create " *helia-daemon-test*")
                                :command (list bin "--root" ,root-var "daemon" "--no-watch")
                                :noquery t)))
          (helia-executable bin))
     (unwind-protect
         (progn
           (let ((deadline (+ (float-time) 120)))
             (while (and (not (file-exists-p sock)) (< (float-time) deadline) (process-live-p proc))
               (accept-process-output proc 0.05)))
           (unless (file-exists-p sock)
             (error "daemon did not start: %s" (with-current-buffer " *helia-daemon-test*" (buffer-string))))
           ,@body)
       (helia-daemon-close sock)
       (when (process-live-p proc) (interrupt-process proc))
       (let ((deadline (+ (float-time) 10)))
         (while (and (process-live-p proc) (< (float-time) deadline))
           (accept-process-output proc 0.05)))
       (ignore-errors (delete-directory ,root-var t)))))

(defun helia-preview-test--equations ()
  "Buffer ranges (BEG . END) of every $..$ in the buffer (not `\\$')."
  (save-excursion
    (goto-char (point-min))
    (let (out)
      (while (re-search-forward "\\(?:^\\|[^\\]\\)\\(\\$[^$]*\\$\\)" nil t)
        (push (cons (match-beginning 1) (match-end 1)) out)
        (goto-char (match-end 1)))
      (nreverse out))))

(defun helia-preview-test--assert-previews ()
  "Assert every equation of the buffer has an SVG preview overlay over it."
  (let ((eqs (helia-preview-test--equations)))
    (should eqs)
    (dolist (r eqs)
      (let ((ov (seq-find (lambda (o) (and (= (overlay-start o) (car r)) (= (overlay-end o) (cdr r))))
                          (helia-preview--overlays))))
        (should ov)
        (let ((img (overlay-get ov 'display)))
          (should (eq (car-safe img) 'image))
          (should (eq (plist-get (cdr img) :type) 'svg))
          (should (string-match-p "<svg" (plist-get (cdr img) :data)))
          (let ((asc (plist-get (cdr img) :ascent)))
            ;; Inline math sits on the baseline; display math is centered.
            (should (if (equal (overlay-get ov 'helia-preview-kind) "math") (numberp asc) (eq asc 'center))))
          (when (image-type-available-p 'svg)
            ;; librsvg can parse it.
            (should (image-type-available-p (plist-get (cdr img) :type)))))))
    (length eqs)))

(ert-deftest helia-preview-test-e2e-daemon ()
  (helia-preview-test--with-daemon root
    (let ((helia-preview--cache (make-hash-table :test 'equal))
          (helia-preview--cache-order nil)
          (helia-preview-cache-directory nil))
      (with-current-buffer (find-file-noselect (expand-file-name "entries/min-0007.hel" root))
        (unwind-protect
            (progn
              (should (helia-preview--socket))
              (helia-preview-buffer)
              (should (helia-preview-wait 60))
              (should (= (helia-preview-test--assert-previews) 12))
              (should (= (length helia-preview--ovs) 12))
              ;; Clear and re-preview: every SVG is in the client cache now.
              (helia-preview-clear)
              (should (null (helia-preview--overlays)))
              (helia-preview-buffer)
              (should (helia-preview-wait 60))
              (should (= (plist-get helia-preview--last-stats :cached) 12))
              (helia-preview-test--assert-previews)
              ;; Fragment at point.
              (helia-preview-clear)
              (goto-char (point-min)) (search-forward "$sigma in")
              (helia-preview-fragment-at-point)
              (should (helia-preview-wait 30))
              (should (= (length (helia-preview--overlays)) 1))
              ;; dwim on a preview removes it.
              (goto-char (overlay-start (car (helia-preview--overlays))))
              (helia-preview-dwim)
              (should (null (helia-preview--overlays))))
          (set-buffer-modified-p nil)
          (kill-buffer))))))

(defun helia-preview-test--typeset ()
  "Fragments the last response typeset (now or streamed)."
  (+ (plist-get helia-preview--last-stats :rendered) (plist-get helia-preview--last-stats :deferred)))

(ert-deftest helia-preview-test-e2e-auto-mode-edits ()
  (helia-preview-test--with-daemon root
    (let ((helia-preview--cache (make-hash-table :test 'equal))
          (helia-preview--cache-order nil)
          (helia-preview-idle-delay 0.05))
      (with-current-buffer (find-file-noselect (expand-file-name "entries/min-0009.hel" root))
        (unwind-protect
            (progn
              (helia-preview-auto-mode 1)
              (should (helia-preview-wait 60))
              (let ((n (helia-preview-test--assert-previews)))
                ;; Non-ASCII text in front of everything: offsets stay right,
                ;; nothing is re-rendered.
                (goto-char (point-min))
                (insert "// Ünïcødé ∑ 日本語 🙂\n")
                (should (helia-preview-wait 30))
                (should (= (helia-preview-test--typeset) 0))
                (should (= (helia-preview-test--assert-previews) n))
                ;; Edit inside one formula: only it is re-rendered.
                (goto-char (point-min))
                (search-forward "$f(n)$")
                (backward-char 2)
                (insert "+1")
                (goto-char (point-max))  ; leave the fragment so it shows
                (should (helia-preview-wait 30))
                (should (= (helia-preview-test--typeset) 1))
                (should (= (helia-preview-test--assert-previews) n))
                ;; A new formula appears; a deleted one disappears.
                (goto-char (point-max))
                (insert "\nNew: $alpha + beta$ ok.\n")
                (should (helia-preview-wait 30))
                (should (= (helia-preview-test--assert-previews) (1+ n)))
                (goto-char (point-min))
                (search-forward "$alpha + beta$")
                (replace-match "")
                (should (helia-preview-wait 30))
                (should (= (helia-preview-test--assert-previews) n))
                (should (= (length (seq-filter #'overlay-buffer helia-preview--ovs)) n))))
          (helia-preview-auto-mode -1)
          (set-buffer-modified-p nil)
          (kill-buffer))))))

(ert-deftest helia-preview-test-e2e-cli-fallback ()
  (let* ((bin (or (helia-preview-test--binary) (ert-skip "no helia binary (cargo build -p helia-cli)")))
         (root (helia-preview-test--temp-project))
         (helia-executable bin)
         (helia-preview--cache (make-hash-table :test 'equal))
         (helia-preview--cache-order nil))
    (unwind-protect
        (with-current-buffer (find-file-noselect (expand-file-name "entries/min-0007.hel" root))
          (unwind-protect
              (progn
                (should-not (helia-preview--socket))
                ;; Unsaved non-ASCII text goes through --stdin.
                (goto-char (point-min))
                (insert "// ∑ café\n")
                (helia-preview-buffer)
                (should (helia-preview-wait 120))
                (should (= (helia-preview-test--assert-previews) 12)))
            (set-buffer-modified-p nil)
            (kill-buffer)))
      (delete-directory root t))))

;;; Benchmark (HELIA_PREVIEW_BENCH=1): printed, not asserted.

(defun helia-preview-test--ms (t0)
  "Milliseconds since T0."
  (* 1000.0 (- (float-time) t0)))

(ert-deftest helia-preview-test-bench ()
  (unless (getenv "HELIA_PREVIEW_BENCH") (ert-skip "set HELIA_PREVIEW_BENCH=1"))
  (helia-preview-test--with-daemon root
    (let ((helia-preview--cache (make-hash-table :test 'equal))
          (helia-preview--cache-order nil)
          (helia-preview-idle-delay 0.0)
          (file (expand-file-name "entries/min-0500.hel" root)))
      (with-temp-file file
        (insert "#helia.meta(title: [Many formulas])\n\n")
        (dotimes (i 500)
          (insert (format "Line %d: $x_%d^2 + y_%d = z_(%d)$ and more text.\n" i i i i))))
      (with-current-buffer (find-file-noselect file)
        (unwind-protect
            (let (t0 first full warm edit)
              (switch-to-buffer (current-buffer))
              (goto-char (point-min))
              ;; Let the initial build finish first (it holds the project lock).
              (helia-daemon-request (helia-preview--socket) "build.status")
              ;; Cold: time to first preview (visible window first) and to all.
              (setq t0 (float-time))
              ;; Batch windows span the whole buffer: pretend 40 lines show.
              (cl-letf (((symbol-function 'window-end)
                         (lambda (&rest _) (save-excursion (goto-char (point-min)) (forward-line 40) (point)))))
                (helia-preview-buffer))
              (while (not (seq-some (lambda (o) (overlay-get o 'display)) (helia-preview--overlays)))
                (accept-process-output nil 0.001))
              (setq first (helia-preview-test--ms t0))
              (helia-preview-wait 120)
              (setq full (helia-preview-test--ms t0))
              (message "bench: cold: first preview %.1f ms, all 500 fragments %.1f ms (server %s)"
                       first full helia-preview--last-stats)
              ;; Warm: everything in the client cache (clear + re-preview).
              (helia-preview-clear)
              (setq t0 (float-time))
              (helia-preview-buffer)
              (helia-preview-wait 60)
              (setq warm (helia-preview-test--ms t0))
              (message "bench: warm full buffer (client cache) %.1f ms (server %s)" warm helia-preview--last-stats)
              ;; Per edit with auto mode: edit inside one formula, time to the new image.
              (helia-preview-auto-mode 1)
              (helia-preview-wait 60)
              (let ((times nil))
                (dotimes (k 20)
                  (goto-char (point-min))
                  (search-forward (format "z_(%d)$" (* 20 k)))
                  (backward-char 2)
                  (insert "1")
                  (goto-char (point-min))
                  (setq t0 (float-time))
                  (helia-preview--flush (current-buffer))
                  (helia-preview-wait 30)
                  (push (helia-preview-test--ms t0) times))
                (setq edit (/ (apply #'+ times) (length times)))
                (message "bench: per edit (auto mode, cold formula) mean %.1f ms, max %.1f ms (server %s)"
                         edit (apply #'max times) helia-preview--last-stats))
              ;; Edits outside formulas: nothing re-rendered.
              (let ((times nil))
                (dotimes (_ 20)
                  (goto-char (point-min)) (insert "x")
                  (setq t0 (float-time))
                  (helia-preview--flush (current-buffer))
                  (helia-preview-wait 30)
                  (push (helia-preview-test--ms t0) times))
                (message "bench: per edit outside formulas mean %.1f ms (server %s)"
                         (/ (apply #'+ times) (length times)) helia-preview--last-stats)))
          (helia-preview-auto-mode -1)
          (set-buffer-modified-p nil)
          (kill-buffer))))))

(provide 'helia-preview-test)

;;; helia-preview-test.el ends here
