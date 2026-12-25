(define activityline-seconds 5)

(define (first-line text)
  (define lines (ui-split text "\n"))
  (if (null? (cdr lines)) text (string-append (car lines) " …")))

(define (fit text columns)
  (cond ((<= (string-length text) columns) text)
        ((< columns 1) "")
        (else (string-append (substring text 0 (- columns 1)) "…"))))

(define (operation-values event field)
  (map (lambda (operation) (ui-field (cadr operation) field)) (ui-field event "operations")))

(define (launch? args) (member (ui-field args "action") '("start" "start_batch")))

(define (call-state event args)
  (define states (operation-values event "state"))
  (cond ((or (not (ui-field event "result")) (member "running" states)) "running")
        ((or (ui-field event "failed") (member "error" states)) "error")
        ((and (launch? args) (null? states)) "unknown")
        (else "success")))

(define (call-time event args)
  (define times (map string->number (operation-values event "elapsed")))
  (cond ((not (launch? args)) (ui-field event "elapsed"))
        ((null? times) #f)
        (else (number->string (apply max times)))))

(define (call-source event args)
  (define commands (or (ui-field args "commands") '()))
  (cond ((pair? commands) (list "shell" (car commands)))
        ((ui-field args "command") (list "shell" (ui-field args "command")))
        ((ui-field args "source") (list "scheme" (ui-field args "source")))
        (else (list "text" (or (ui-field args "action") (ui-field args "path") (ui-field args "query") (ui-field event "raw"))))))

(define (more-commands args)
  (define count (length (or (ui-field args "commands") '())))
  (if (> count 1) (string-append "  +" (number->string (- count 1))) ""))

(define (call-row event args columns)
  (define label (ui-field event "label"))
  (define time (call-time event args))
  (define more (more-commands args))
  (define source (call-source event args))
  (define used
    (+ 4 (string-length label) (string-length more)
       (if time (+ 2 (string-length (elapsed-seconds time))) 0)))
  (tool-row (call-state event args) label
    (ui-row (ui-highlight (car source) (fit (first-line (cadr source)) (- columns used)))
            (ui-style "muted" more))
    time))

(define (last-call event args columns)
  (if (ui-prefix (ui-field event "label") "subagents")
      (delegation-row event args)
      (call-row event args columns)))

(define (render-activityline event)
  (define agent (and event (ui-field event "agent")))
  (define args (or (and event (ui-field event "arguments")) '()))
  (define columns (if event (string->number (ui-field event "width")) 0))
  (cond ((not event) "")
        (agent (ui-row (ui-style "accent" agent) "  "
                 (last-call event args (- columns (string-length agent) 2))))
        (else (last-call event args columns))))
