;;; helia-daemon.el --- JSON-RPC transport for the helia daemon -*- lexical-binding: t -*-

;; Copyright (C) 2026 the helia authors
;; SPDX-License-Identifier: 0BSD

;; Author: helia authors
;; Version: 0.1.0
;; Package-Requires: ((emacs "28.1"))
;; Keywords: languages, tools
;; URL: https://example.invalid/helia

;;; Commentary:

;; A minimal synchronous JSON-RPC 2.0 client over a Unix domain socket,
;; for talking to `helia daemon` (see docs/manual/cli.md).  The transport
;; is deliberately dumb: one request in flight is answered by reading
;; from the socket until a complete, framed message with a matching id
;; arrives.  This is adequate for an interactive editor client; it is
;; not a pipelining client.
;;
;; Framing is pluggable via `helia-daemon-framing': the default is
;; newline-delimited JSON (one JSON value per line), with an
;; alternative Content-Length-header framing (as LSP uses) available
;; as `content-length'.
;;
;; This file has no dependency on `helia.el' so it can be tested and
;; reused independently (e.g. from a future LSP-adjacent tool).

;;; Code:

(require 'cl-lib)
(require 'subr-x)

(defgroup helia-daemon nil
  "JSON-RPC transport to the helia daemon."
  :group 'tools
  :prefix "helia-daemon-")

(defcustom helia-daemon-framing 'newline
  "Wire framing used to talk to the helia daemon.
Either the symbol `newline' (one JSON document per line, the
default) or `content-length' (an HTTP-style `Content-Length'
header followed by a blank line and the JSON body, as LSP
uses)."
  :type '(choice (const :tag "Newline-delimited JSON" newline)
                  (const :tag "Content-Length framing" content-length))
  :group 'helia-daemon)

(defcustom helia-daemon-connect-timeout 2.0
  "Seconds to wait for a socket connection attempt."
  :type 'number
  :group 'helia-daemon)

(defcustom helia-daemon-request-timeout 10.0
  "Seconds to wait for a response to a JSON-RPC request."
  :type 'number
  :group 'helia-daemon)

(defvar helia-daemon--connections (make-hash-table :test 'equal)
  "Map from socket path to a live `helia-daemon--conn' struct.")

(defvar helia-daemon-notification-functions nil
  "Abnormal hook run for every JSON-RPC notification from a daemon.
Each function is called with three arguments: the socket path,
the notification's method (a string) and its params (decoded as
plists).  Errors are caught and reported with `message'.")

(cl-defstruct (helia-daemon--conn (:constructor helia-daemon--conn-create))
  process
  (socket nil :documentation "The socket path this connection talks to.")
  (buffer "" :documentation "Accumulated undecoded bytes from the socket.")
  (next-id 0)
  (pending (make-hash-table :test 'eql) :documentation "id -> response plist, once arrived.")
  (callbacks (make-hash-table :test 'eql)
             :documentation "id -> (CALLBACK . ERRBACK) of asynchronous requests."))

;;; Framing

(defun helia-daemon--encode-frame (json-string)
  "Wrap JSON-STRING in the wire framing selected by `helia-daemon-framing'."
  (pcase helia-daemon-framing
    ('newline (concat json-string "\n"))
    ('content-length
     (let ((nbytes (string-bytes json-string)))
       (concat "Content-Length: " (number-to-string nbytes) "\r\n\r\n" json-string)))
    (_ (error "helia-daemon: unknown framing %S" helia-daemon-framing))))

(defun helia-daemon--try-decode-frame (buffer-string)
  "Try to pull one complete framed message out of BUFFER-STRING.
Return (JSON-STRING . REST) if a full frame is available, else nil.
Dispatches on `helia-daemon-framing'."
  (pcase helia-daemon-framing
    ('newline
     (let ((nl (string-search "\n" buffer-string)))
       (when nl
         (cons (substring buffer-string 0 nl) (substring buffer-string (1+ nl))))))
    ('content-length
     (let ((hdr-end (string-search "\r\n\r\n" buffer-string)))
       (when hdr-end
         (let* ((header (substring buffer-string 0 hdr-end))
                (len (when (string-match "Content-Length: *\\([0-9]+\\)" header)
                       (string-to-number (match-string 1 header))))
                (body-start (+ hdr-end 4)))
           (when (and len (>= (- (length buffer-string) body-start) len))
             (cons (substring buffer-string body-start (+ body-start len))
                   (substring buffer-string (+ body-start len))))))))
    (_ (error "helia-daemon: unknown framing %S" helia-daemon-framing))))

;;; Connection management

(defun helia-daemon--filter (proc chunk)
  "Process filter accumulating CHUNK for PROC and dispatching complete frames."
  (let ((conn (process-get proc 'helia-daemon-conn)))
    (if (and (eq helia-daemon-framing 'newline) (not (string-search "\n" chunk)))
        ;; Large responses (SVGs) arrive in many chunks: keep them in a
        ;; list (newest first) and concatenate once, when a frame can be
        ;; complete, instead of copying the growing buffer per chunk.
        (push chunk (process-get proc 'helia-daemon-chunks))
      (let ((pending (process-get proc 'helia-daemon-chunks)))
        (process-put proc 'helia-daemon-chunks nil)
        (setf (helia-daemon--conn-buffer conn)
              (apply #'concat (helia-daemon--conn-buffer conn) (nreverse (cons chunk pending)))))
      (let (frame)
        (while (setq frame (helia-daemon--try-decode-frame (helia-daemon--conn-buffer conn)))
          (setf (helia-daemon--conn-buffer conn) (cdr frame))
          (helia-daemon--dispatch conn (car frame)))))))

(defun helia-daemon--dispatch (conn json-string)
  "Decode JSON-STRING and deliver it.
A response to an asynchronous request goes to its callback; other
responses are stored keyed by their \"id\" in CONN's pending
table; notifications run `helia-daemon-notification-functions'."
  (condition-case err
      (let* ((msg (json-parse-string json-string :object-type 'plist
                                      :array-type 'list
                                      :null-object nil
                                      :false-object :json-false))
             (id (plist-get msg :id))
             (cbs (and id (gethash id (helia-daemon--conn-callbacks conn)))))
        (cond
         (cbs
          (remhash id (helia-daemon--conn-callbacks conn))
          (condition-case cb-err
              (if (plist-get msg :error)
                  (when (cdr cbs) (funcall (cdr cbs) (plist-get msg :error)))
                (funcall (car cbs) (plist-get msg :result)))
            (error (message "helia-daemon: callback failed: %S" cb-err))))
         (id (puthash id msg (helia-daemon--conn-pending conn)))
         ((plist-get msg :method)
          (let ((method (plist-get msg :method))
                (params (plist-get msg :params))
                (socket (helia-daemon--conn-socket conn)))
            (dolist (fn helia-daemon-notification-functions)
              (condition-case hook-err
                  (funcall fn socket method params)
                (error (message "helia-daemon: notification handler failed: %S" hook-err))))))))
    (error (message "helia-daemon: failed to decode message: %s" err))))

(defun helia-daemon--get-connection (socket-path)
  "Return a live connection to SOCKET-PATH, creating one if needed."
  (let ((conn (gethash socket-path helia-daemon--connections)))
    (unless (and conn (process-live-p (helia-daemon--conn-process conn)))
      (setq conn (helia-daemon--connect socket-path))
      (puthash socket-path conn helia-daemon--connections))
    conn))

(defun helia-daemon--connect (socket-path)
  "Open a new Unix-domain socket connection to SOCKET-PATH."
  (unless (file-exists-p socket-path)
    (error "helia-daemon: no socket at %s (is `helia daemon' running?)" socket-path))
  ;; Adaptive read buffering delays small reads (a splice after an edit)
  ;; by several milliseconds: turn it off for this connection.
  (let* ((process-adaptive-read-buffering nil)
         (proc (make-network-process
                :name "helia-daemon"
                :family 'local
                :service socket-path
                :coding 'utf-8-unix
                :noquery t))
         (conn (helia-daemon--conn-create :process proc :socket socket-path)))
    (process-put proc 'helia-daemon-conn conn)
    (set-process-filter proc #'helia-daemon--filter)
    (set-process-query-on-exit-flag proc nil)
    conn))

(defun helia-daemon-close (socket-path)
  "Close and forget any connection to SOCKET-PATH."
  (let ((conn (gethash socket-path helia-daemon--connections)))
    (when conn
      (ignore-errors (delete-process (helia-daemon--conn-process conn)))
      (remhash socket-path helia-daemon--connections))))

(defun helia-daemon-available-p (socket-path)
  "Return non-nil if SOCKET-PATH looks like a reachable daemon socket."
  (and socket-path
       (file-exists-p socket-path)
       (condition-case nil
           (progn (helia-daemon--get-connection socket-path) t)
         (error nil))))

;;; JSON encoding
;;
;; We hand-roll a tiny encoder instead of relying on `json-encode' (whose
;; treatment of nil as [] vs {} vs null is ambiguous) or on `json-serialize'
;; (which wants hash-tables for objects).  Callers build params as alists
;; of (STRING-OR-SYMBOL . VALUE); an empty alist or nil encodes as `{}'.

(defun helia-daemon--json-alist-p (value)
  "Return non-nil if VALUE looks like a string-keyed alist, e.g. (( \"k\" . V) ...).
By convention (kept consistent with `helia-daemon--json-plist-p'
below) alists built for JSON encoding use string keys, and
plists use keyword keys, so the two never overlap."
  (and (consp value)
       (consp (car value))
       (stringp (caar value))))

(defun helia-daemon--json-plist-p (value)
  "Return non-nil if VALUE looks like a keyword-keyed plist, e.g. (:k V ...)."
  (and (consp value)
       (keywordp (car value))
       (cl-evenp (length value))))

(defun helia-daemon--json-encode-string (s)
  "Encode S as a JSON string literal.
Uses the native serializer (fast for whole buffer texts), which
also escapes every control character."
  (decode-coding-string (json-serialize (substring-no-properties s)) 'utf-8 t))

(defun helia-daemon--json-encode (value)
  "Encode VALUE as JSON: numbers, strings, symbols, alists, plists, lists, vectors.
Objects can be given either as a string-keyed alist
\((\"k\" . v) ...) or a keyword-keyed plist (:k v ...); see
`helia-daemon--json-alist-p' and `helia-daemon--json-plist-p'."
  (cond
   ((eq value :json-false) "false")
   ((eq value :json-null) "null")
   ((eq value t) "true")
   ((null value) "{}")
   ((keywordp value) (helia-daemon--json-encode-string (substring (symbol-name value) 1)))
   ((symbolp value) (helia-daemon--json-encode-string (symbol-name value)))
   ((numberp value) (number-to-string value))
   ((stringp value) (helia-daemon--json-encode-string value))
   ((helia-daemon--json-alist-p value)
    (concat "{"
            (mapconcat (lambda (pair)
                         (concat (helia-daemon--json-encode-string (car pair))
                                 ":" (helia-daemon--json-encode (cdr pair))))
                       value ",")
            "}"))
   ((helia-daemon--json-plist-p value)
    (concat "{"
            (mapconcat (lambda (k)
                         (concat (helia-daemon--json-encode-string (substring (symbol-name k) 1))
                                 ":" (helia-daemon--json-encode (plist-get value k))))
                       (cl-loop for (k _v) on value by #'cddr collect k)
                       ",")
            "}"))
   ((or (vectorp value) (listp value))
    (concat "[" (mapconcat #'helia-daemon--json-encode (append value nil) ",") "]"))
   (t (error "helia-daemon: cannot encode value %S as JSON" value))))

;;; Requests

(defun helia-daemon--encode-request (id method params)
  "Return the JSON-RPC 2.0 request string for METHOD/PARAMS/ID."
  (helia-daemon--json-encode
   `(("jsonrpc" . "2.0")
     ("id" . ,id)
     ("method" . ,method)
     ("params" . ,params))))

(defun helia-daemon-request (socket-path method &optional params)
  "Send METHOD/PARAMS to the daemon at SOCKET-PATH and return the result.
Blocks (via `accept-process-output') until a response with a
matching id arrives or `helia-daemon-request-timeout' elapses.
Signals an error if the daemon returns a JSON-RPC error object."
  (let* ((conn (helia-daemon--get-connection socket-path))
         (id (cl-incf (helia-daemon--conn-next-id conn)))
         (payload (helia-daemon--encode-request id method params))
         (frame (helia-daemon--encode-frame payload)))
    (process-send-string (helia-daemon--conn-process conn) frame)
    (let ((deadline (+ (float-time) helia-daemon-request-timeout))
          (table (helia-daemon--conn-pending conn))
          (proc (helia-daemon--conn-process conn))
          response)
      (while (and (not (setq response (gethash id table)))
                  (< (float-time) deadline)
                  (process-live-p proc))
        (accept-process-output proc 0.05))
      (remhash id table)
      (cond
       ((null response)
        (error "helia-daemon: timed out waiting for response to %s" method))
       ((plist-get response :error)
        (let ((err (plist-get response :error)))
          (error "helia-daemon: %s (%s)"
                 (plist-get err :message)
                 (or (plist-get err :code) "?"))))
       (t (plist-get response :result))))))

(defun helia-daemon-request-async (socket-path method params callback &optional errback)
  "Send METHOD/PARAMS to the daemon at SOCKET-PATH without waiting.
CALLBACK is called with the result when the response arrives (from
the process filter); ERRBACK, if non-nil, with the JSON-RPC error
object (a plist with :code, :message, :data).  Return the request
id.  Signals an error only if the connection cannot be opened."
  (let* ((conn (helia-daemon--get-connection socket-path))
         (id (cl-incf (helia-daemon--conn-next-id conn))))
    (puthash id (cons callback errback) (helia-daemon--conn-callbacks conn))
    (process-send-string (helia-daemon--conn-process conn)
                         (helia-daemon--encode-frame (helia-daemon--encode-request id method params)))
    id))

(defun helia-daemon-cancel (socket-path id)
  "Forget the callbacks of asynchronous request ID on SOCKET-PATH.
The response, when it arrives, is dropped."
  (let ((conn (gethash socket-path helia-daemon--connections)))
    (when conn (remhash id (helia-daemon--conn-callbacks conn)))))

(provide 'helia-daemon)

;;; helia-daemon.el ends here
