;;; helia-test.el --- Tests for helia.el and helia-daemon.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; Covers: JSON-RPC request encoding and frame decoding (both framings),
;; project root discovery, todo status cycling, query-row to
;; tabulated-list conversion, and an end-to-end test against a tiny fake
;; daemon (a local `make-network-process' server living in this same
;; Emacs process) that answers `entries.list', `kinds.list',
;; `query.run', and `entry.set'.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia-daemon)
(require 'helia)

;;; Helpers

(defmacro helia-test--with-temp-dir (var &rest body)
  "Bind VAR to a fresh temporary directory for BODY, deleting it after."
  (declare (indent 1))
  `(let ((,var (make-temp-file "helia-test-" t)))
     (unwind-protect
         (progn ,@body)
       (ignore-errors (delete-directory ,var t)))))

;;; Framing

(ert-deftest helia-test-frame-newline-roundtrip ()
  (let ((helia-daemon-framing 'newline))
    (let ((frame (helia-daemon--encode-frame "{\"a\":1}")))
      (should (equal frame "{\"a\":1}\n"))
      (let ((decoded (helia-daemon--try-decode-frame frame)))
        (should (equal (car decoded) "{\"a\":1}"))
        (should (equal (cdr decoded) ""))))))

(ert-deftest helia-test-frame-newline-partial ()
  (let ((helia-daemon-framing 'newline))
    (should (null (helia-daemon--try-decode-frame "{\"a\":1")))))

(ert-deftest helia-test-frame-newline-multiple ()
  (let ((helia-daemon-framing 'newline))
    (let* ((buf "{\"a\":1}\n{\"b\":2}\n")
           (first (helia-daemon--try-decode-frame buf))
           (second (helia-daemon--try-decode-frame (cdr first))))
      (should (equal (car first) "{\"a\":1}"))
      (should (equal (car second) "{\"b\":2}"))
      (should (equal (cdr second) "")))))

(ert-deftest helia-test-frame-content-length-roundtrip ()
  (let ((helia-daemon-framing 'content-length))
    (let ((frame (helia-daemon--encode-frame "{\"a\":1}")))
      (should (equal frame "Content-Length: 7\r\n\r\n{\"a\":1}"))
      (let ((decoded (helia-daemon--try-decode-frame frame)))
        (should (equal (car decoded) "{\"a\":1}"))
        (should (equal (cdr decoded) ""))))))

(ert-deftest helia-test-frame-content-length-partial-body ()
  (let ((helia-daemon-framing 'content-length))
    (should (null (helia-daemon--try-decode-frame "Content-Length: 7\r\n\r\n{\"a\"")))))

(ert-deftest helia-test-frame-content-length-partial-header ()
  (let ((helia-daemon-framing 'content-length))
    (should (null (helia-daemon--try-decode-frame "Content-Length: 7\r\n")))))

;;; JSON-RPC request encoding

(ert-deftest helia-test-encode-request-basic ()
  (let ((payload (helia-daemon--encode-request 3 "kinds.list" nil)))
    (let ((parsed (json-parse-string payload :object-type 'plist :array-type 'list)))
      (should (equal (plist-get parsed :jsonrpc) "2.0"))
      (should (equal (plist-get parsed :id) 3))
      (should (equal (plist-get parsed :method) "kinds.list"))
      (should (null (plist-get parsed :params))))))

(ert-deftest helia-test-encode-request-with-params ()
  (let* ((payload (helia-daemon--encode-request
                    1 "entry.set"
                    '(("id" . "sss-01") ("field" . "status") ("value" . "done"))))
         (parsed (json-parse-string payload :object-type 'plist :array-type 'list)))
    (should (equal (plist-get parsed :method) "entry.set"))
    (let ((params (plist-get parsed :params)))
      (should (equal (plist-get params :id) "sss-01"))
      (should (equal (plist-get params :field) "status"))
      (should (equal (plist-get params :value) "done")))))

(ert-deftest helia-test-json-encode-nested-and-arrays ()
  (let* ((encoded (helia-daemon--json-encode
                    '(("fields" . (("title" . "Hello \"World\"")))
                      ("tags" . ("a" "b" "c")))))
         (parsed (json-parse-string encoded :object-type 'plist :array-type 'list)))
    (should (equal (plist-get (plist-get parsed :fields) :title) "Hello \"World\""))
    (should (equal (plist-get parsed :tags) '("a" "b" "c")))))

;;; Root discovery

(ert-deftest helia-test-root-discovery-finds-ancestor ()
  (helia-test--with-temp-dir root
    (write-region "" nil (expand-file-name "helia.toml" root))
    (let* ((sub (expand-file-name "entries/nested/" root)))
      (make-directory sub t)
      (should (file-equal-p (helia-root sub) root)))))

(ert-deftest helia-test-root-discovery-accepts-legacy-forest-toml ()
  (helia-test--with-temp-dir root
    (write-region "" nil (expand-file-name "forest.toml" root))
    (let* ((sub (expand-file-name "entries/" root)))
      (make-directory sub t)
      (should (file-equal-p (helia-root sub) root)))))

(ert-deftest helia-test-root-discovery-nil-when-absent ()
  (helia-test--with-temp-dir dir
    (should (null (helia-root dir)))))

(ert-deftest helia-test-root-or-error-signals ()
  (helia-test--with-temp-dir dir
    (should-error (helia-root-or-error) :type 'error)))

;; This test relies on there being no helia.toml above the system temp
;; directory; guard it so a stray helia.toml near /tmp can't break CI.
(ert-deftest helia-test-root-or-error-under-real-fixture ()
  (helia-test--with-temp-dir root
    (write-region "" nil (expand-file-name "helia.toml" root))
    (let ((default-directory (file-name-as-directory root)))
      (should (file-equal-p (helia-root-or-error) root)))))

;;; Socket path resolution

(ert-deftest helia-test-socket-path-relative ()
  (let ((helia-daemon-socket ".helia/daemon.sock"))
    (should (equal (helia--socket-path "/tmp/myproject/")
                   (expand-file-name ".helia/daemon.sock" "/tmp/myproject/")))))

(ert-deftest helia-test-socket-path-absolute ()
  (let ((helia-daemon-socket "/var/run/helia.sock"))
    (should (equal (helia--socket-path "/tmp/myproject/") "/var/run/helia.sock"))))

(ert-deftest helia-test-socket-path-function ()
  (let ((helia-daemon-socket (lambda (root) (concat root "custom.sock"))))
    (should (equal (helia--socket-path "/tmp/myproject/") "/tmp/myproject/custom.sock"))))

;;; Status cycling

(ert-deftest helia-test-next-status-cycle ()
  (let ((helia-status-cycle '("pending" "in-progress" "done")))
    (should (equal (helia--next-status "pending") "in-progress"))
    (should (equal (helia--next-status "in-progress") "done"))
    (should (equal (helia--next-status "done") "pending"))))

(ert-deftest helia-test-next-status-unknown-current ()
  (let ((helia-status-cycle '("pending" "in-progress" "done")))
    (should (equal (helia--next-status "cancelled") "pending"))
    (should (equal (helia--next-status nil) "pending"))))

;;; Row -> tabulated-list conversion

(ert-deftest helia-test-rows-to-tabulated-empty ()
  (let ((conv (helia--query-rows-to-tabulated nil)))
    (should (null (cdr conv)))
    (should (vectorp (car conv)))))

(ert-deftest helia-test-rows-to-tabulated-scalar-columns ()
  (let* ((rows '((:X "sss-01" :Due "2026-10-01")
                 (:X "sss-02" :Due "2026-11-01")))
         (conv (helia--query-rows-to-tabulated rows))
         (format (car conv))
         (entries (cdr conv)))
    (should (equal (aref format 0) '("X" 24 t)))
    (should (equal (aref format 1) '("Due" 24 t)))
    (should (= (length entries) 2))
    (should (equal (elt (cadr (car entries)) 0) "sss-01"))
    (should (equal (elt (cadr (car entries)) 1) "2026-10-01"))
    ;; The row plist itself is kept as the tabulated-list ID so RET can
    ;; recover structured values.
    (should (equal (car (car entries)) (car rows)))))

(ert-deftest helia-test-rows-to-tabulated-entry-ref-display ()
  (let* ((rows (list (list :X (list :id "sss-01" :title "Some Entry"))))
         (conv (helia--query-rows-to-tabulated rows))
         (entries (cdr conv)))
    (should (equal (elt (cadr (car entries)) 0) "Some Entry"))))

(ert-deftest helia-test-row-entry-ref-found ()
  (let ((row (list :X "text" :Y (list :id "sss-42" :title "T"))))
    (should (equal (helia--row-entry-ref row) "sss-42"))))

(ert-deftest helia-test-row-entry-ref-absent ()
  (let ((row (list :X "text" :Y 42)))
    (should (null (helia--row-entry-ref row)))))

;;; Fake daemon: a local Unix-socket JSON-RPC server implemented in elisp,
;;; used to exercise the client end to end without a real `helia daemon'.

(defvar helia-test--fake-daemon-entries
  (list (list :id "sss-01" :title "First" :kind "note")
        (list :id "sss-02" :title "Second Todo" :kind "todo"))
  "Canned `entries.list' response for the fake daemon.")

(defvar helia-test--fake-daemon-kinds
  (list (list :name "note" :skeletons (list :default "note skeleton"))
        (list :name "todo" :skeletons (list :default "todo skeleton" :with-due "todo w/ due")))
  "Canned `kinds.list' response for the fake daemon.")

(defvar helia-test--fake-daemon-sets nil
  "Records of (id field value) received via `entry.set', newest first.")

(defun helia-test--fake-daemon-handle (method params)
  "Return the JSON-RPC result for METHOD/PARAMS, per the fake daemon's script."
  (pcase method
    ("entries.list" helia-test--fake-daemon-entries)
    ("kinds.list" helia-test--fake-daemon-kinds)
    ("query.run"
     (list (list :X (list :id "sss-02" :title "Second Todo") :Due "2026-10-01")))
    ("entry.set"
     (push (list (plist-get params :id) (plist-get params :field) (plist-get params :value))
           helia-test--fake-daemon-sets)
     (list :ok t))
    (_ (error "helia-test: fake daemon has no handler for %s" method))))

(defun helia-test--fake-daemon-filter (proc chunk)
  "Process filter for a fake-daemon client connection PROC."
  (let ((acc (concat (or (process-get proc 'helia-test-buffer) "") chunk)))
    (let (nl)
      (while (setq nl (string-search "\n" acc))
        (let* ((line (substring acc 0 nl))
               (rest (substring acc (1+ nl))))
          (setq acc rest)
          (helia-test--fake-daemon-reply proc line))))
    (process-put proc 'helia-test-buffer acc)))

(defun helia-test--fake-daemon-reply (proc line)
  "Decode request LINE, dispatch it, and write a JSON-RPC response to PROC."
  (let* ((req (json-parse-string line :object-type 'plist :array-type 'list))
         (id (plist-get req :id))
         (method (plist-get req :method))
         (params (plist-get req :params)))
    (condition-case err
        (let ((result (helia-test--fake-daemon-handle method params)))
          (process-send-string
           proc
           (concat (helia-daemon--json-encode
                    (list (cons "jsonrpc" "2.0") (cons "id" id) (cons "result" result)))
                   "\n")))
      (error
       (process-send-string
        proc
        (concat (helia-daemon--json-encode
                 (list (cons "jsonrpc" "2.0") (cons "id" id)
                       (cons "error" (list (cons "code" -32000)
                                            (cons "message" (format "%s" err))))))
                "\n"))))))

(defun helia-test--start-fake-daemon (socket-path)
  "Start a fake daemon server listening on SOCKET-PATH.  Return the process."
  (ignore-errors (delete-file socket-path))
  (make-network-process
   :name "helia-test-fake-daemon"
   :server t
   :family 'local
   :service socket-path
   :filter #'helia-test--fake-daemon-filter
   :noquery t))

(defmacro helia-test--with-fake-daemon (socket-var &rest body)
  "Bind SOCKET-VAR to a running fake daemon's socket path for BODY."
  (declare (indent 1))
  `(helia-test--with-temp-dir helia-test--dir
     (let* ((,socket-var (expand-file-name "daemon.sock" helia-test--dir))
            (helia-test--server (helia-test--start-fake-daemon ,socket-var))
            (helia-test--fake-daemon-sets nil))
       (unwind-protect
           (progn ,@body)
         (ignore-errors (delete-process helia-test--server))
         (helia-daemon-close ,socket-var)))))

(ert-deftest helia-test-fake-daemon-entries-list ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let ((result (helia-daemon-request socket "entries.list")))
        (should (= (length result) 2))
        (should (equal (plist-get (car result) :id) "sss-01"))))))

(ert-deftest helia-test-fake-daemon-kinds-list ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let ((result (helia-daemon-request socket "kinds.list")))
        (should (equal (plist-get (car result) :name) "note"))
        (should (equal (plist-get (cadr result) :name) "todo"))))))

(ert-deftest helia-test-fake-daemon-query-run ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let ((result (helia-daemon-request socket "query.run" '(("program" . "?X -: entry ?X")))))
        (should (= (length result) 1))
        (should (equal (plist-get (plist-get (car result) :X) :id) "sss-02"))))))

(ert-deftest helia-test-fake-daemon-entry-set ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (helia-daemon-request socket "entry.set"
                          '(("id" . "sss-02") ("field" . "status") ("value" . "done")))
      (should (equal (car helia-test--fake-daemon-sets) '("sss-02" "status" "done"))))))

(ert-deftest helia-test-fake-daemon-unknown-method-errors ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (should-error (helia-daemon-request socket "no.such.method") :type 'error))))

;;; End-to-end through helia.el's own dispatch (daemon-reachable path)

(ert-deftest helia-test-e2e-entries-list-and-completing-display ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let* ((helia-daemon-socket socket)
             (entries (helia--entries-list "/irrelevant-root/")))
        (should (= (length entries) 2))
        (should (equal (helia--entry-display (car entries)) "First — sss-01 [note]"))))))

(ert-deftest helia-test-e2e-kinds-and-skeleton-names ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let* ((helia-daemon-socket socket)
             (kinds (helia--kinds-list "/irrelevant-root/"))
             (todo (seq-find (lambda (k) (equal (helia--kind-name k) "todo")) kinds)))
        (should todo)
        (should (equal (sort (helia--kind-skeleton-names todo) #'string<)
                        '("default" "with-due")))))))

(ert-deftest helia-test-e2e-query-run-and-tabulated ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let* ((helia-daemon-socket socket)
             (rows (helia--query-run "/irrelevant-root/" "?X -: entry ?X"))
             (conv (helia--query-rows-to-tabulated rows)))
        (should (equal (elt (cadr (car (cdr conv))) 0) "Second Todo"))))))

(ert-deftest helia-test-e2e-entry-set-status ()
  (let ((helia-daemon-framing 'newline))
    (helia-test--with-fake-daemon socket
      (let ((helia-daemon-socket socket))
        (helia--entry-set "/irrelevant-root/" "sss-02" "status" "in-progress")
        (should (equal (car helia-test--fake-daemon-sets) '("sss-02" "status" "in-progress")))))))

(provide 'helia-test)

;;; helia-test.el ends here
