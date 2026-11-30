;;; helia-actions.el --- Run project actions from Emacs -*- lexical-binding: t; -*-

;; Actions are declared in entries with `helia.action(name:, description:,
;; params:, ...)' and run by the daemon (`action.list', `action.run').
;; `helia-run-action' picks one, prompts for its parameters, previews the
;; concrete edits (a dry run) in *helia action*, and applies them on
;; confirmation.  `helia-action-list' lists the project's actions.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'helia)

(defconst helia-actions--buffer "*helia action*"
  "Buffer showing action previews and results.")

;;; RPC

(defun helia-actions--rpc (root method &optional params)
  "Call METHOD/PARAMS on the daemon of ROOT, turning RPC errors into `user-error's."
  (condition-case err
      (helia--rpc root method params)
    (error
     (let* ((msg (error-message-string err))
            (code (and (string-match "(\\(-?[0-9]+\\))\\'" msg)
                       (string-to-number (match-string 1 msg))))
            (text (string-trim
                   (replace-regexp-in-string
                    "\\`helia-daemon: \\| *(-?[0-9]+)\\'" "" msg))))
       (pcase code
         (-32001 (user-error "helia: action not permitted: %s" text))
         (-32602 (user-error "helia: bad action or parameters: %s" text))
         (_ (user-error "helia: %s failed: %s" method text)))))))

(defun helia-actions--list (root)
  "Return the actions of the project at ROOT (`action.list') as plists."
  (unless (helia-daemon-reachable-p root)
    (user-error "helia: actions require a running daemon (`helia daemon')"))
  (helia-actions--rpc root "action.list"))

;;; Parameters

(defun helia-actions--format-value (value)
  "Render a decoded JSON VALUE (a default, an edit field) for display."
  (cond
   ((null value) "null")
   ((eq value :json-false) "false")
   ((eq value t) "true")
   ((stringp value) value)
   ((numberp value) (number-to-string value))
   ((and (listp value) (not (keywordp (car value))))
    (mapconcat #'helia-actions--format-value value ", "))
   (t (helia-daemon--json-encode value))))

(defun helia-actions--convert (param input)
  "Convert the string INPUT for PARAM (a plist) to its JSON value.
Signal a `user-error' when INPUT does not parse as the param's type."
  (let ((type (or (plist-get param :type) "string"))
        (name (plist-get param :name)))
    (pcase type
      ("int"
       (unless (string-match-p "\\`[-+]?[0-9]+\\'" input)
         (user-error "helia: %s must be an integer, got %S" name input))
       (string-to-number input))
      ("number"
       (unless (string-match-p "\\`[-+]?\\([0-9]+\\.?[0-9]*\\|\\.[0-9]+\\)\\([eE][-+]?[0-9]+\\)?\\'" input)
         (user-error "helia: %s must be a number, got %S" name input))
       (string-to-number input))
      ("list" (vconcat (split-string input "," t "[ \t\n]+")))
      (_ input))))

(defun helia-actions--read-param (param)
  "Prompt for PARAM (a plist from `action.list').
Return (t . VALUE) for a value to send, or nil to omit the param."
  (let* ((name (plist-get param :name))
         (type (or (plist-get param :type) "string"))
         (optional (eq (plist-get param :optional) t))
         (default (plist-get param :default))
         (desc (concat name " (" type (if optional ", optional" "")
                       (if default (format ", default %s" (helia-actions--format-value default)) "")
                       ")")))
    (if (equal type "bool")
        (cons t (if (y-or-n-p (concat desc "? ")) t :json-false))
      (let (input)
        (while (progn
                 (setq input (string-trim (read-string (concat desc ": "))))
                 ;; A required param without a default must be given.
                 (and (string-empty-p input) (not optional) (null default))))
        (unless (string-empty-p input)
          (cons t (helia-actions--convert param input)))))))

(defun helia-actions--params-object (pairs)
  "Build the JSON params object from PAIRS, a list of (NAME . CELL).
CELL is (t . VALUE) to send VALUE, or nil to omit NAME entirely.
Returns a string-keyed alist for `helia-daemon--json-encode' (nil,
encoding as {}, when every param is omitted)."
  (cl-loop for (name . cell) in pairs
           when cell
           collect (cons name (let ((v (cdr cell)))
                                ;; Lists as vectors, so `()' is `[]', not `{}'.
                                (if (and v (listp v)) (vconcat v) (or v :json-null))))))

(defun helia-actions--read-params (action)
  "Prompt for every param of ACTION in order; return the params object."
  (helia-actions--params-object
   (mapcar (lambda (p) (cons (plist-get p :name) (helia-actions--read-param p)))
           (plist-get action :params))))

;;; Choosing an action

(defun helia-actions--read-action (actions)
  "Choose one of ACTIONS with `completing-read'; return its plist."
  (unless actions (user-error "helia: this project declares no actions"))
  (let* ((table (mapcar (lambda (a) (cons (plist-get a :name) a)) actions))
         (width (apply #'max (mapcar (lambda (c) (length (car c))) table)))
         (completion-extra-properties
          (list :annotation-function
                (lambda (name)
                  (let ((a (cdr (assoc name table))))
                    (when a
                      (concat (make-string (max 1 (- (+ width 2) (length name))) ?\s)
                              (format "[%s] " (or (plist-get a :permission) "?"))
                              (or (plist-get a :description) "")))))))
         (name (completing-read "Action: " table nil t)))
    (or (cdr (assoc name table)) (user-error "helia: no action %S" name))))

;;; Display

(defun helia-actions--describe-edit (edit)
  "One line describing the concrete EDIT (a plist)."
  (let ((op (plist-get edit :op)))
    (concat (format "%s" (or op "?"))
            (cl-loop for (k v) on edit by #'cddr
                     unless (eq k :op)
                     concat (format " %s=%s" (substring (symbol-name k) 1)
                                    (helia-actions--format-value v))))))

(defun helia-actions--describe-result (r)
  "One line describing the per-edit result R (a plist)."
  (concat (format "  [%s] %s: %s" (plist-get r :index) (plist-get r :op) (plist-get r :status))
          (if (plist-get r :id) (format " %s" (plist-get r :id)) "")
          (if (plist-get r :field) (format " %s" (plist-get r :field)) "")
          (if (plist-get r :message) (format " -- %s" (plist-get r :message)) "")))

(defun helia-actions--created-ids (result)
  "The IDs of entries RESULT (an `action.run' result) created."
  (cl-loop for r in (plist-get result :results)
           when (and (equal (plist-get r :op) "create")
                     (equal (plist-get r :status) "applied")
                     (plist-get r :id))
           collect (plist-get r :id)))

(defun helia-actions--summary (result)
  "A one-line summary of RESULT (an `action.run' result)."
  (let ((dry (eq (plist-get result :dry_run) t))
        (created (helia-actions--created-ids result)))
    (format "%s: %s %s edit(s), %s unchanged, %s conflict(s), %s error(s)%s%s"
            (or (plist-get result :action) "action")
            (if dry "would apply" "applied")
            (or (plist-get result :applied) 0)
            (or (plist-get result :unchanged) 0)
            (or (plist-get result :conflicts) 0)
            (or (plist-get result :errors) 0)
            (if created (format "; created %s" (string-join created ", ")) "")
            (if (and (not dry) (not (eq (plist-get result :ok) t))) " (nothing written)" ""))))

(defun helia-actions--insert-result (result)
  "Insert a description of RESULT (an `action.run' result) at point."
  (insert (if (eq (plist-get result :dry_run) t) "Preview" "Result")
          (format " of %s (entry %s, permission %s)\n\n"
                  (plist-get result :action) (plist-get result :entry)
                  (plist-get result :permission)))
  (insert "Edits:\n")
  (if (plist-get result :edits)
      (dolist (e (plist-get result :edits))
        (insert "  " (helia-actions--describe-edit e) "\n"))
    (insert "  (none)\n"))
  (when (plist-get result :results)
    (insert "\nStatus:\n")
    (dolist (r (plist-get result :results))
      (insert (helia-actions--describe-result r) "\n")))
  (dolist (p (plist-get result :paths))
    (insert "wrote " p "\n"))
  (insert "\n" (helia-actions--summary result) "\n"))

(defun helia-actions--show (result &optional append)
  "Show RESULT in `helia-actions--buffer' (after its contents if APPEND)."
  (with-current-buffer (get-buffer-create helia-actions--buffer)
    (let ((inhibit-read-only t))
      (unless append (erase-buffer))
      (goto-char (point-max))
      (when append (insert "\n"))
      (helia-actions--insert-result result))
    (special-mode)
    (current-buffer)))

;;; Commands

(defun helia-actions--run (root name params dry-run)
  "Run action NAME with PARAMS against ROOT; DRY-RUN previews only."
  (helia-actions--rpc root "action.run"
                   `(("name" . ,name)
                     ("params" . ,params)
                     ("dry_run" . ,(if dry-run t :json-false)))))

;;;###autoload
(defun helia-run-action (&optional no-preview)
  "Run a project action, prompting for its name and parameters.
First shows the concrete edits of a dry run in *helia action* and asks
before applying them.  With a prefix argument NO-PREVIEW, apply at
once.  Returns the `action.run' result that was applied, or nil."
  (interactive "P")
  (let* ((root (helia-root-or-error))
         (action (helia-actions--read-action (helia-actions--list root)))
         (name (plist-get action :name))
         (params (helia-actions--read-params action)))
    (if (or no-preview
            (let* ((preview (helia-actions--run root name params t))
                   (buf (helia-actions--show preview)))
              (display-buffer buf)
              (cond
               ((not (eq (plist-get preview :ok) t))
                (message "%s" (helia-actions--summary preview))
                nil)
               (t (y-or-n-p "Apply these edits? ")))))
        (let* ((result (helia-actions--run root name params nil))
               (buf (helia-actions--show result (not no-preview))))
          (unless (eq (plist-get result :ok) t) (display-buffer buf))
          (message "%s" (helia-actions--summary result))
          result)
      (message "helia: action %s not applied" name)
      nil)))

;;;###autoload
(defun helia-action-list ()
  "Show the project's actions in a buffer."
  (interactive)
  (let ((actions (helia-actions--list (helia-root-or-error)))
        (buf (get-buffer-create "*helia actions*")))
    (with-current-buffer buf
      (let ((inhibit-read-only t))
        (erase-buffer)
        (if (null actions)
            (insert "No actions.\n")
          (dolist (a actions)
            (insert (propertize (or (plist-get a :name) "?") 'face 'bold)
                    (format "  [%s]  (entry %s)\n"
                            (plist-get a :permission) (plist-get a :entry)))
            (when (plist-get a :description)
              (insert "  " (plist-get a :description) "\n"))
            (dolist (p (plist-get a :params))
              (insert (format "    %s: %s%s%s\n"
                              (plist-get p :name) (plist-get p :type)
                              (if (eq (plist-get p :optional) t) ", optional" "")
                              (if (plist-get p :default)
                                  (format ", default %s"
                                          (helia-actions--format-value (plist-get p :default)))
                                ""))))
            (insert "\n"))))
      (special-mode)
      (goto-char (point-min)))
    (display-buffer buf)
    buf))

(provide 'helia-actions)
;;; helia-actions.el ends here
