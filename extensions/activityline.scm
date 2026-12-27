(define activityline-seconds 5)

(define (fit text columns)
  (cond ((< columns 1) "")
        ((<= (ui-width text) columns) text)
        (else (string-append (ui-take-columns text (- columns 1)) "…"))))

(define (operation-values event field)
  (map (lambda (operation) (ui-field (cadr operation) field)) (ui-field event "operations")))

(define (launch? args) (ui-field args "commands"))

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
  (define label (ui-field event "label"))
  (cond ((delegation-tool? label)
         (let ((message (ui-field args "message")))
           (list "text" (string-append (delegation-detail event args)
             (if message (string-append "  " message) "")))))
        ((pair? commands) (list "shell" (ui-field (car commands) "command")))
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
    (+ 4 (ui-width label) (ui-width more)
       (if time (+ 2 (ui-width (elapsed-label time))) 0)))
  (targeted-tool-row "activity.tool." (call-state event args) label
    (ui-row (ui-highlight (car source) (fit (first-line (cadr source)) (- columns used)))
            (ui-style "muted" more))
    time))

(define (last-call event args columns)
  (define label (ui-field event "label"))
  (if (legacy-delegation? label)
      (delegation-row event args)
      (call-row event args columns)))

(define frames '("⠋" "⠙" "⠹" "⠸" "⠼" "⠴" "⠦" "⠧" "⠇" "⠏"))

(define (activity-session)
  (define facts (ui-measurements))
  (and facts (ui-field facts "session")))

(define (reasoning? session)
  (and session (equal? (ui-field session "state") "streaming") (ui-field session "reasoning")))

(define (activity-linger)
  (if (reasoning? (activity-session)) 0 activityline-seconds))

(define (render-activityline event)
  (define session (activity-session))
  (define busy (and session (equal? (ui-field session "state") "streaming")))
  (define frame (and busy (ui-field session "frame")))
  (define spinner (if frame (ui-row (ui-target "activity.spinner" (list-ref frames (modulo (string->number frame) (length frames)))) "  ") ""))
  (define agent (and event (ui-field event "agent")))
  (define args (or (and event (ui-field event "arguments")) '()))
  (define columns (if event (- (string->number (ui-field event "width")) (if frame 3 0)) 0))
  (ui-row spinner
    (cond ((and (reasoning? session) (not event)) (ui-target "activity.reasoning" "Reasoning"))
        ((not event) "")
        (agent (ui-row (ui-target "activity.agent" agent) "  "
                 (last-call event args (- columns (ui-width agent) 2))))
        (else (last-call event args columns)))))
