(define (tool-view mode) (string-append " Tools · " (if (equal? mode "full") "Subagents" "Main") " \n ↑↓ scroll · Ctrl+O output · Esc close \nNo tool calls yet\n2 1"))

(define (icon state)
  (cond ((equal? state "running") (ui-style "number" "● "))
        ((equal? state "ok") (ui-style "string" "✓ "))
        ((equal? state "launch") (ui-style "accent" "▸ "))
        (else (ui-style "error" "✗ "))))

(define (program language text)
  (ui-fill (ui-style "code" (ui-highlight language text))))

(define (job-line report jobs)
  (let* ((id (car (ui-split report " [running]: ")))
         (state (and jobs (ui-field jobs id))))
    (if state
        (ui-row (icon (if (equal? state "exit status: 0") "ok" state)) id "  " state)
        (ui-style "muted" (string-append id "  at launch")))))

(define (launch-lines commands reports jobs)
  (if (null? commands) (ui-column)
      (ui-column
        (if (null? reports) (ui-column) (job-line (car reports) jobs))
        (program "shell" (car commands))
        (launch-lines (cdr commands) (if (null? reports) reports (cdr reports)) jobs))))

(define (worker-state state)
  (cond ((equal? state "running") "running")
        ((equal? state "ready") "ready for review")
        ((equal? state "failed") "failed")
        ((equal? state "save_failed") "save failed")
        ((equal? state "context_stop") "context stop")
        ((equal? state "closed") "closed")
        (else (error "Unknown worker state" state))))

(define (worker-context count)
  (if (not count) ""
      (let* ((used (/ (* 100 (string->number count)) 400000))
             (remaining (exact (floor (+ 0.5 (max 0 (- 100 used))))))
             (role (cond ((>= used 75) "error") ((>= used 50) "number") (else "string"))))
        (ui-style role (string-append "  Context: " (number->string remaining) "% remaining")))))

(define (worker-card event args result full)
  (define context (worker-context (ui-field args "tokens")))
  (define settlement (ui-field event "settlement"))
  (define (failure field label)
    (let* ((value (and settlement (ui-field settlement field)))
           (message (and value (if (equal? field "error") value (ui-field value "Err")))))
      (if message (ui-style "error" (string-append label message)) (ui-column))))
  (ui-column
    (ui-row (ui-field args "id") " " (ui-style "accent" (ui-field args "role"))
      "  " (ui-field args "model") "  " (worker-state (ui-field args "state"))
      context)
    (if full
        (ui-column (ui-field args "message") result
          (failure "error" "Failed: ") (failure "save" "Save failed: ")
          (failure "cleanup" "Cleanup failed: ")
          (if settlement
              (apply ui-column (map (lambda (item) (ui-style "error" (string-append "Rejected steering: " item)))
                                    (ui-field settlement "rejected")))
              (ui-column)))
        (ui-column))))

(define (tool-card event)
  (define label (ui-field event "label"))
  (define args (ui-field event "arguments"))
  (define full (equal? (ui-field event "mode") "full"))
  (define result (ui-field event "result"))
  (cond ((equal? label "worker") (worker-card event args result full))
        ((ui-prefix label "subagents")
          (ui-column (ui-row (ui-style "accent" "Subagent ") (or (ui-field args "role") (ui-field args "id") (ui-field args "action")) "  "
            (if result (car (ui-split result ": /")) (ui-field args "action")))
            (if full (or (ui-field args "message") "") (ui-column))))
        (else (command-card event))))

(define (elapsed-seconds time)
  (let ((tenths (exact (floor (+ (* 10 (string->number time)) 0.5)))))
    (string-append (number->string (quotient tenths 10)) "."
                   (number->string (modulo tenths 10)) "s")))

(define (command-card event)
  (define args (ui-field event "arguments"))
  (define label (ui-field event "label"))
  (define result (ui-field event "result"))
  (define full (equal? (ui-field event "mode") "full"))
  (define command (ui-field args "command"))
  (define action (ui-field args "action"))
  (define launch (member action '("start" "start_batch")))
  (define shell (and result (equal? label "shell") (ui-json result)))
  (define source (ui-field args "source"))
  (define paths (ui-field args "paths"))
  (define time (ui-field event "elapsed"))
  (define state
    (cond ((not result) "running")
          ((or (equal? result "Cancelled") (ui-prefix result "Tool failed:")) "failed")
          (launch "launch")
          ((and shell (not (equal? (ui-field shell "status") "0"))) "failed")
          (else "ok")))
  (define inline (and command (not launch) (= 1 (length (ui-split command "\n")))))
  (define detail
    (cond (inline (ui-highlight "shell" command))
          (action action)
          ((ui-field args "path") (ui-field args "path"))
          ((or command source) "")
          (else (ui-field event "raw"))))
  (ui-column
    (ui-row (icon state) (ui-style "accent" (ui-style "bold" label)) "  " detail
      (if time (ui-style "muted" (string-append "  " (elapsed-seconds time))) ""))
    (cond
      (launch (launch-lines (if command (list command) (ui-field args "commands"))
                 (if result (ui-split result "\n") '()) (ui-field event "jobs")))
      ((and command (not inline)) (program "shell" command))
      (source (ui-column (apply ui-column (map (lambda (path) (ui-style "muted" (string-append "  " path))) paths))
                         (program "scheme" source)))
      ((and full (ui-field args "edits")) (ui-highlight "json" (ui-field event "raw")))
      (else (ui-column)))
    (if (and full result (not (and launch (ui-field event "live") (ui-prefix result "Job "))))
      (ui-column (ui-style "muted" "  ── Result")
        (if shell (ui-column (string-append "  Exit " (or (ui-field shell "status") "signal"))
                             (ui-field shell "stdout") (ui-style "error" (ui-field shell "stderr"))) result))
      (ui-column))
    (if full "" (ui-column))))
