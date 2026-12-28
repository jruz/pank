(define (lifecycle-command event tool)
  (define name (if (equal? tool "shell") "bash" tool))
  (string-append "{\"directories\":[\"hooks\",\"~/.pi/agent/agent-config-hooks\"],"
    "\"program\":" (json-string event) ",\"arguments\":"
    (if (equal? event "on_input") "[]" "[\"pi\"]")
    ",\"timeout\":300,\"tool\":" (json-string name) "}"))

(define (lifecycle-result event output)
  (cond ((equal? output "") #f)
        ((equal? event "on_tool")
         (let ((block (json-at output "/block")))
           (cond ((equal? block "false") #f)
                 ((equal? block "true") (json-text (json-at output "/reason")))
                 (else "Invalid on_tool decision"))))
        ((equal? (json-at output "/status") "\"warning\"")
         (json-text (json-at output "/reason")))
        (else output)))
