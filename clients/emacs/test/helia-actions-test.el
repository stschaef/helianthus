;;; helia-actions-test.el --- Tests for helia-actions.el -*- lexical-binding: t -*-

;; Run with:
;;   emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-actions-test.el \
;;     -f ert-run-tests-batch-and-exit

;;; Commentary:

;; A fake daemon (a stub of `helia--rpc' recording every call) answers
;; `action.list' and `action.run'; prompts are stubbed with `cl-letf'.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'helia-actions)

(defconst helia-actions-test--actions
  (list (list :name "add-paper" :entry "actions" :permission "network"
              :description "Add a paper as a reference entry"
              :params (list (list :name "id" :type "string" :optional :json-false :default nil)
                            (list :name "key" :type "string" :optional t :default nil)
                            (list :name "reading" :type "string" :optional t :default "to-read")))
        (list :name "log" :entry "actions" :permission "create"
              :description "Log a number"
              :params (list (list :name "count" :type "int" :optional :json-false :default nil)
                            (list :name "weight" :type "number" :optional t :default 1.5)
                            (list :name "tags" :type "list" :optional t :default nil)
                            (list :name "urgent" :type "bool" :optional t :default :json-false))))
  "What the fake daemon's `action.list' returns (decoded).")

(defun helia-actions-test--result (dry-run)
  "A fake `action.run' result."
  (list :ok t
        :dry_run (if dry-run t :json-false)
        :action "add-paper" :entry "actions" :permission "network"
        :edits (list (list :op "create" :kind "reference" :title "A paper"
                           :fields (list :doi "10.1/x")))
        :applied 1 :unchanged 0 :conflicts 0 :errors 0
        :results (list (list :index 0 :op "create"
                             :status (if dry-run "ok" "applied")
                             :id (unless dry-run "smith2020")))
        :paths (unless dry-run (list "/f/smith2020.hel"))))

(defmacro helia-actions-test--with-daemon (calls handler &rest body)
  "Run BODY with a fake daemon.
CALLS is bound to a list of (METHOD . PARAMS), in call order (read
it after BODY with (reverse CALLS) -- it is pushed onto).  HANDLER
is a function of (METHOD PARAMS) returning the result."
  (declare (indent 2))
  `(let ((,calls nil))
     (cl-letf (((symbol-function 'helia-root-or-error) (lambda () "/f/"))
               ((symbol-function 'helia-daemon-reachable-p) (lambda (_) t))
               ((symbol-function 'display-buffer) #'ignore)
               ((symbol-function 'helia--rpc)
                (lambda (_root method &optional params)
                  (push (cons method params) ,calls)
                  (funcall ,handler method params))))
       ,@body)))

(defun helia-actions-test--handler (method params)
  "Default fake daemon."
  (pcase method
    ("action.list" helia-actions-test--actions)
    ("action.run" (helia-actions-test--result (eq (alist-get "dry_run" params nil nil #'equal) t)))))

(defun helia-actions-test--answers (answers)
  "A `read-string' stub returning ANSWERS in order, recording prompts."
  (lambda (prompt &rest _)
    (push prompt helia-actions-test--prompts)
    (or (pop (car answers)) "")))

(defvar helia-actions-test--prompts nil)

(ert-deftest helia-actions-list-parsing ()
  (helia-actions-test--with-daemon calls #'helia-actions-test--handler
    (let ((buf (helia-action-list)))
      (should (equal (mapcar #'car calls) '("action.list")))
      (with-current-buffer buf
        (let ((s (buffer-string)))
          (should (string-match-p "^add-paper  \\[network\\]  (entry actions)" s))
          (should (string-match-p "Add a paper as a reference entry" s))
          (should (string-match-p "reading: string, optional, default to-read" s))
          (should (string-match-p "weight: number, optional, default 1.5" s))
          (should (string-match-p "count: int\n" s)))))))

(ert-deftest helia-actions-completing-read-annotates ()
  (let (annot)
    (cl-letf (((symbol-function 'completing-read)
               (lambda (_prompt table &rest _)
                 (setq annot (plist-get completion-extra-properties :annotation-function))
                 (should (equal (mapcar #'car table) '("add-paper" "log")))
                 "log")))
      (should (equal (plist-get (helia-actions--read-action helia-actions-test--actions) :name) "log"))
      (should (string-match-p "\\[network\\] Add a paper" (funcall annot "add-paper")))
      (should (string-match-p "\\[create\\] Log a number" (funcall annot "log"))))
    (should-error (helia-actions--read-action nil) :type 'user-error)))

(ert-deftest helia-actions-params-optional-omitted ()
  (let* ((answers (list (list "2401.00001" "" "")))
         (helia-actions-test--prompts nil))
    (cl-letf (((symbol-function 'read-string) (helia-actions-test--answers answers)))
      (should (equal (helia-actions--read-params (car helia-actions-test--actions))
                     '(("id" . "2401.00001"))))
      (should (equal (reverse helia-actions-test--prompts)
                     '("id (string): " "key (string, optional): "
                       "reading (string, optional, default to-read): "))))))

(ert-deftest helia-actions-params-required-reprompts ()
  (let* ((answers (list (list "" "  " "x")))
         (helia-actions-test--prompts nil))
    (cl-letf (((symbol-function 'read-string) (helia-actions-test--answers answers)))
      (should (equal (helia-actions--read-param (list :name "id" :type "string" :optional :json-false))
                     '(t . "x")))
      (should (= (length helia-actions-test--prompts) 3)))))

(ert-deftest helia-actions-params-type-conversion ()
  (let* ((answers (list (list "42" "2.5" "a, b ,c")))
         (helia-actions-test--prompts nil)
         yn-prompt)
    (cl-letf (((symbol-function 'read-string) (helia-actions-test--answers answers))
              ((symbol-function 'y-or-n-p) (lambda (p) (setq yn-prompt p) nil)))
      (let ((obj (helia-actions--read-params (cadr helia-actions-test--actions))))
        (should (equal obj '(("count" . 42) ("weight" . 2.5)
                             ("tags" . ["a" "b" "c"]) ("urgent" . :json-false))))
        (should (equal yn-prompt "urgent (bool, optional, default false)? "))
        (should (equal (helia-daemon--json-encode obj)
                       "{\"count\":42,\"weight\":2.5,\"tags\":[\"a\",\"b\",\"c\"],\"urgent\":false}")))))
  ;; Bad numbers are user errors.
  (should-error (helia-actions--convert '(:name "n" :type "int") "4.2") :type 'user-error)
  (should-error (helia-actions--convert '(:name "n" :type "number") "abc") :type 'user-error)
  (should (equal (helia-actions--convert '(:name "n" :type "number") "-3") -3))
  (should (equal (helia-actions--convert '(:name "l" :type "list") " , ") [])))

(ert-deftest helia-actions-params-object-encoding ()
  (should (null (helia-actions--params-object '(("a") ("b")))))
  (should (equal (helia-daemon--json-encode (helia-actions--params-object '(("a") ("b")))) "{}"))
  (should (equal (helia-daemon--json-encode
                  (helia-actions--params-object '(("a" t . "x") ("b") ("c" t . ("p" "q")) ("d" t . t))))
                 "{\"a\":\"x\",\"c\":[\"p\",\"q\"],\"d\":true}")))

(defun helia-actions-test--run (prefix yes answers)
  "Run `helia-run-action' choosing add-paper; YES answers the apply prompt.
Return (RESULT CALLS APPLY-ASKED)."
  (let ((answers (list answers))
        (helia-actions-test--prompts nil)
        asked result)
    (helia-actions-test--with-daemon calls #'helia-actions-test--handler
      (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) "add-paper"))
                ((symbol-function 'read-string) (helia-actions-test--answers answers))
                ((symbol-function 'y-or-n-p) (lambda (p) (setq asked p) yes)))
        (setq result (helia-run-action prefix))
        (list result (reverse calls) asked)))))

(ert-deftest helia-actions-run-dry-run-then-apply ()
  (pcase-let ((`(,result ,calls ,asked)
               (helia-actions-test--run nil t '("2401.00001" "smith" ""))))
    (should (equal asked "Apply these edits? "))
    (should (equal calls
                   '(("action.list")
                     ("action.run" ("name" . "add-paper")
                      ("params" ("id" . "2401.00001") ("key" . "smith"))
                      ("dry_run" . t))
                     ("action.run" ("name" . "add-paper")
                      ("params" ("id" . "2401.00001") ("key" . "smith"))
                      ("dry_run" . :json-false)))))
    (should (equal (helia-actions--created-ids result) '("smith2020")))
    (with-current-buffer helia-actions--buffer
      (let ((s (buffer-string)))
        (should (string-match-p "Preview of add-paper" s))
        (should (string-match-p "create kind=reference title=A paper fields={\"doi\":\"10.1/x\"}" s))
        (should (string-match-p "\\[0\\] create: ok" s))
        (should (string-match-p "Result of add-paper" s))
        (should (string-match-p "\\[0\\] create: applied smith2020" s))
        (should (string-match-p "applied 1 edit(s).*created smith2020" s))))
    (should (string-match-p "created smith2020" (helia-actions--summary result)))))

(ert-deftest helia-actions-run-declined ()
  (pcase-let ((`(,result ,calls ,_) (helia-actions-test--run nil nil '("x" "" ""))))
    (should (null result))
    (should (equal (mapcar #'car calls) '("action.list" "action.run")))
    (should (eq (alist-get "dry_run" (cdr (nth 1 calls)) nil nil #'equal) t))))

(ert-deftest helia-actions-run-prefix-skips-preview ()
  (pcase-let ((`(,result ,calls ,asked) (helia-actions-test--run '(4) nil '("x" "" ""))))
    (should (null asked))
    (should (equal (mapcar #'car calls) '("action.list" "action.run")))
    (should (eq (alist-get "dry_run" (cdr (nth 1 calls)) nil nil #'equal) :json-false))
    (should (eq (plist-get result :ok) t))))

(ert-deftest helia-actions-rpc-errors ()
  (dolist (case '((-32001 "action.run: permission create requires --allow-edit" "action not permitted: action.run: permission create requires --allow-edit")
                  (-32602 "unknown action nope" "bad action or parameters: unknown action nope")
                  (-32603 "boom" "action.run failed: boom")))
    (helia-actions-test--with-daemon calls
        (lambda (method _)
          (if (equal method "action.list")
              helia-actions-test--actions
            (error "helia-daemon: %s (%s)" (nth 1 case) (nth 0 case))))
      (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) "add-paper"))
                ((symbol-function 'read-string) (lambda (&rest _) "x")))
        (let ((err (should-error (helia-run-action) :type 'user-error)))
          (should (equal (cadr err) (concat "helia: " (nth 2 case))))
          (should (= (length calls) 2))))))
  ;; No daemon.
  (cl-letf (((symbol-function 'helia-root-or-error) (lambda () "/f/"))
            ((symbol-function 'helia-daemon-reachable-p) (lambda (_) nil)))
    (should-error (helia-run-action) :type 'user-error)))

(provide 'helia-actions-test)
;;; helia-actions-test.el ends here
