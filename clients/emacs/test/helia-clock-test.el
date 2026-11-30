;;; helia-clock-test.el --- Tests for helia-clock.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-clock-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: the `helia clock' CLI argument lists; clock in / out / cancel /
;; status / report against a fake daemon (a Unix-socket JSON-RPC server in
;; elisp keeping a running clock), the mode-line indicator (title, local
;; counting between refreshes, stale flag, cleared on clock-out), reverting
;; the entry clock-out wrote, and the CLI fallback with a fake `helia'.

;;; Code:

(require 'ert)
(require 'helia-clock)

;;; Fake daemon with clock state

(defvar helia-clock-test--calls nil "Requests (method . params) received, newest first.")
(defvar helia-clock-test--running nil "The fake running clock: plist (:id :start) or nil.")
(defvar helia-clock-test--stale nil "Whether the fake daemon reports the clock as stale.")
(defvar helia-clock-test--entry-path nil "The path clock.out reports as written.")

(defun helia-clock-test--handle (method params)
  "Answer METHOD/PARAMS like the real `clock.*' methods."
  (push (cons method params) helia-clock-test--calls)
  (pcase method
    ("clock.status"
     (if helia-clock-test--running
         (list :running t :id (plist-get helia-clock-test--running :id) :title "Write the paper"
               :start (plist-get helia-clock-test--running :start) :minutes 5
               :stale (if helia-clock-test--stale t :json-false)
               :reason (if helia-clock-test--stale "running for more than 12 hours" nil))
       (list :running :json-false :stale :json-false)))
    ("clock.in"
     (let ((closed (when helia-clock-test--running
                     (list :id (plist-get helia-clock-test--running :id) :start "s" :end "e" :minutes 30 :path "p"))))
       (setq helia-clock-test--running (list :id (plist-get params :id)
                                          :start (or (plist-get params :at) "2026-09-24T12:00+02:00")))
       (append (list :id (plist-get params :id) :start (plist-get helia-clock-test--running :start) :already :json-false)
               (when closed (list :closed closed)))))
    ("clock.out"
     (unless helia-clock-test--running (error "no clock is running"))
     (prog1 (list :id (plist-get helia-clock-test--running :id) :start (plist-get helia-clock-test--running :start)
                  :end (or (plist-get params :at) "2026-09-24T12:45+02:00") :minutes 45
                  :path helia-clock-test--entry-path)
       (setq helia-clock-test--running nil)))
    ("clock.cancel"
     (prog1 (list :cancelled (if helia-clock-test--running
                                 (list :id (plist-get helia-clock-test--running :id) :start "x")
                               :null))
       (setq helia-clock-test--running nil)))
    ("clock.report"
     (list :from "2026-09-21" :to "2026-09-27" :by (plist-get params :by) :total 225
           :rows (list (list :key "helia" :minutes 150) (list :key "admin" :minutes 45))))
    (_ (error "fake daemon: no handler for %s" method))))

(defun helia-clock-test--filter (proc chunk)
  "Line-framed JSON-RPC filter for fake-daemon connection PROC."
  (let ((acc (concat (or (process-get proc 'buf) "") chunk)) nl)
    (while (setq nl (string-search "\n" acc))
      (let* ((line (substring acc 0 nl))
             (req (json-parse-string line :object-type 'plist :array-type 'list))
             (id (plist-get req :id)))
        (setq acc (substring acc (1+ nl)))
        (process-send-string
         proc
         (concat (helia-daemon--json-encode
                  (condition-case err
                      (list (cons "jsonrpc" "2.0") (cons "id" id)
                            (cons "result" (helia-clock-test--handle (plist-get req :method) (plist-get req :params))))
                    (error (list (cons "jsonrpc" "2.0") (cons "id" id)
                                 (cons "error" (list (cons "code" -32000) (cons "message" (error-message-string err))))))))
                 "\n"))))
    (process-put proc 'buf acc)))

(defmacro helia-clock-test--with-project (&rest body)
  "Run BODY in a temp project served by the fake daemon."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "helia-clock-" t)))
          (sock (expand-file-name "d.sock" root))
          (helia-daemon-framing 'newline)
          (helia-daemon-socket sock)
          (default-directory root)
          (helia-clock-test--calls nil)
          (helia-clock-test--running nil)
          (helia-clock-test--stale nil)
          (helia-clock-test--entry-path (expand-file-name "entries/abc-0001.hel" root))
          (server nil))
     (unwind-protect
         (progn
           (write-region "" nil (expand-file-name "helia.toml" root))
           (make-directory (expand-file-name "entries" root))
           (setq server (make-network-process :name "helia-clock-fake" :server t :family 'local
                                              :service sock :filter #'helia-clock-test--filter :noquery t))
           ,@body)
       (helia-clock-mode-line-mode -1)
       (ignore-errors (delete-process server))
       (helia-daemon-close sock)
       (ignore-errors (delete-directory root t)))))

(ert-deftest helia-clock-cli-args ()
  (should (equal (helia-clock--cli-args "clock.in" '(("id" . "abc-0001") ("at" . nil)))
                 '("clock" "in" "abc-0001" "--json")))
  (should (equal (helia-clock--cli-args "clock.out" '(("at" . "17:30")))
                 '("clock" "out" "--at" "17:30" "--json")))
  (should (equal (helia-clock--cli-args "clock.report" '(("range" . "month") ("by" . "tag")))
                 '("clock" "report" "--range" "month" "--by" "tag" "--json")))
  (should (equal (helia-clock--cli-args "clock.status" nil) '("clock" "status" "--json"))))

(ert-deftest helia-clock-in-out-and-mode-line ()
  (helia-clock-test--with-project
    (should (equal (helia-clock--mode-line-text) ""))
    (helia-clock-in "abc-0001")
    (should (equal (car (car (last helia-clock-test--calls 1))) "clock.in"))
    (should (equal (plist-get (cdr (assoc "clock.in" helia-clock-test--calls)) :id) "abc-0001"))
    (should helia-clock-mode-line-mode)
    (should (memq 'helia-clock-mode-line-string global-mode-string))
    (should (equal (substring-no-properties helia-clock-mode-line-string) "[helia: Write the paper 0:05]"))
    (should (eq (get-text-property 0 'face helia-clock-mode-line-string) 'helia-clock-mode-line))
    ;; Counting locally between refreshes.
    (setq helia-clock--fetched-at (- (float-time) 125))
    (helia-clock--update-mode-line)
    (should (equal (substring-no-properties helia-clock-mode-line-string) "[helia: Write the paper 0:07]"))
    ;; Switching entries reports the closed clock.
    (let ((res (helia-clock-in "abc-0002")))
      (should (equal (plist-get (plist-get res :closed) :id) "abc-0001")))
    ;; Clock out: the interval, an empty mode line, the visited entry reverted.
    (write-region "old\n" nil helia-clock-test--entry-path)
    (let ((buf (find-file-noselect helia-clock-test--entry-path)))
      (sleep-for 1.1)
      (write-region "new\n" nil helia-clock-test--entry-path)
      (let ((res (helia-clock-out "12:45")))
        (should (= (plist-get res :minutes) 45))
        (should (equal (plist-get (cdr (assoc "clock.out" helia-clock-test--calls)) :at) "12:45")))
      (should (equal (with-current-buffer buf (buffer-string)) "new\n"))
      (kill-buffer buf))
    (should (equal helia-clock-mode-line-string ""))
    (helia-clock-mode-line-mode -1)
    (should-not (memq 'helia-clock-mode-line-string global-mode-string))))

(ert-deftest helia-clock-stale-status-and-cancel ()
  (helia-clock-test--with-project
    (setq helia-clock-test--running (list :id "abc-0001" :start "2026-09-23T08:00+02:00")
          helia-clock-test--stale t)
    (let ((s (helia-clock-status)))
      (should (eq (plist-get s :stale) t)))
    (should (string-match-p "stale!" helia-clock-mode-line-string))
    (should (eq (get-text-property 0 'face helia-clock-mode-line-string) 'helia-clock-stale))
    (should (string-match-p "12 hours" (get-text-property 0 'help-echo helia-clock-mode-line-string)))
    (let ((res (helia-clock-cancel)))
      (should (equal (plist-get (plist-get res :cancelled) :id) "abc-0001")))
    (should (equal helia-clock-mode-line-string ""))
    (should-error (helia-clock-out))))

(ert-deftest helia-clock-report-buffer ()
  (helia-clock-test--with-project
    (helia-clock-report "week" "tag")
    (should (equal (plist-get (cdr (assoc "clock.report" helia-clock-test--calls)) :by) "tag"))
    (with-current-buffer "*helia clock report*"
      (should (string-match-p "Clock report by tag (2026-09-21 .. 2026-09-27)" (buffer-string)))
      (should (string-match-p "^helia +2:30" (buffer-string)))
      (should (string-match-p "^Total +3:45" (buffer-string))))))

(ert-deftest helia-clock-cli-fallback ()
  (let* ((root (file-name-as-directory (make-temp-file "helia-clock-cli" t)))
         (default-directory root)
         (helia-daemon-socket (expand-file-name "none.sock" root))
         (fake (expand-file-name "fake-helia" root)))
    (unwind-protect
        (progn
          (write-region "" nil (expand-file-name "helia.toml" root))
          (with-temp-file fake
            (insert "#!/bin/sh\necho \"$@\" >> args.txt\n"
                    "echo '{\"running\": true, \"id\": \"abc-0003\", \"start\": \"2026-09-24T09:00+02:00\", \"minutes\": 61, \"stale\": false}'\n"))
          (set-file-modes fake #o755)
          (let ((helia-executable fake))
            (helia-clock-refresh root)
            (should (equal (substring-no-properties (helia-clock--mode-line-text)) "[helia: abc-0003 1:01]"))
            (should (string-match-p "clock status --json"
                                    (with-temp-buffer
                                      (insert-file-contents (expand-file-name "args.txt" root))
                                      (buffer-string))))))
      (setq helia-clock--status nil)
      (ignore-errors (delete-directory root t)))))

(provide 'helia-clock-test)
;;; helia-clock-test.el ends here
