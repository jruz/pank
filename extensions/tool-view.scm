(define (tool-view mode) (string-append " Tools · " (if (equal? mode "full") "Subagents" "Main") " \n ↑↓ scroll · Ctrl+O output · Esc close · ? help \nNo tool calls yet\n2 1"))

(define (icon prefix state)
  (define glyph (cond ((equal? state "running") "● ")
                      ((equal? state "success") "✓ ")
                      ((equal? state "unknown") "○ ")
                      (else "✗ ")))
  (ui-target (string-append prefix state) glyph))

(define (tool-name label) (ui-target "tools.name" label))

(define (elapsed-pair total base major minor)
  (define remainder (modulo total base))
  (string-append (number->string (quotient total base)) major
    (if (zero? remainder) "" (string-append " " (number->string remainder) minor))))

(define (elapsed-label time)
  (define seconds (string->number time))
  (define whole (exact (floor seconds)))
  (cond ((< seconds 1) (string-append (number->string (exact (floor (* 1000 seconds)))) "ms"))
        ((< seconds 60)
         (let* ((tenths (min 599 (exact (floor (+ (* 10 seconds) 0.5)))))
                (digit (modulo tenths 10)))
           (string-append (number->string (quotient tenths 10))
             (if (zero? digit) "" (string-append "." (number->string digit))) "s")))
        ((< whole 3600) (elapsed-pair whole 60 "m" "s"))
        ((< whole 86400) (elapsed-pair (quotient whole 60) 60 "h" "m"))
        (else (elapsed-pair (quotient whole 3600) 24 "d" "h"))))

(define (targeted-tool-row prefix state label detail time)
  (ui-row (icon prefix state) (ui-target (string-append prefix "name") label)
    (if (equal? detail "") "" (ui-row "  " (ui-target (string-append prefix "command") detail)))
    (if time (ui-target (string-append prefix "duration") (string-append "  " (elapsed-label time))) "")))

(define (tool-row state label detail time)
  (targeted-tool-row "tools." state label detail time))

(define (source-row state label language source time)
  (if (= 1 (length (ui-split source "\n")))
      (tool-row state label (ui-highlight language source) time)
      (ui-column (tool-row state label "" time) (ui-target "tools.command" (ui-highlight language source)))))

(define (operation-field event index field)
  (let ((operation (ui-field (ui-field event "operations") (number->string index))))
    (and operation (ui-field operation field))))

(define (operation-row event index label language source)
  (source-row (or (operation-field event index "state") "unknown") label language source
    (operation-field event index "elapsed")))

(define (operation-rows event index label language sources)
  (if (null? sources) '()
      (cons (operation-row event index label language (car sources))
            (operation-rows event (+ index 1) label language (cdr sources)))))

(define (launch-failures result)
  (cond ((not result) (ui-column))
        ((ui-prefix result "Background job ")
         (apply ui-column (map (lambda (line) (ui-style "error" line))
           (filter (lambda (line) (or (ui-prefix line "Command ")
                                      (> (length (ui-split line ". Launch failed — ")) 1)))
                   (ui-split result "\n")))))
        (else (ui-style "error" result))))

(define (launch-row event index item)
  (define tool (ui-field item "tool"))
  (define arguments (ui-field item "arguments"))
  (define query (and (list? arguments) (ui-field arguments "query")))
  (if tool
      (operation-row event index tool "text" (if (string? query) query ""))
      (operation-row event index "shell" "shell" (ui-field item "command"))))

(define (launch-card event commands)
  (define rows (map (lambda (index) (launch-row event index (list-ref commands index)))
                    (range 0 (length commands))))
  (ui-column (tool-name (ui-field event "label"))
    (apply ui-column rows)
    (launch-failures (ui-field event "result"))))

(define (worker-state state)
  (cond ((equal? state "running") "running")
        ((equal? state "settling") "settling")
        ((equal? state "ready") "ready for review")
        ((equal? state "failed") "failed")
        ((equal? state "save_failed") "save failed")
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
  (define session (ui-field args "session"))
  (define cwd (ui-field args "cwd"))
  (define settlement (ui-field event "settlement"))
  (define (failure field label)
    (let* ((value (and settlement (ui-field settlement field)))
           (message (and value (if (equal? field "error") value (ui-field value "Err")))))
      (if message (ui-style "error" (string-append label message)) (ui-column))))
  (ui-column
    (ui-row (ui-style "accent" (ui-field args "role")) "  " (worker-state (ui-field args "state"))
      "  " (ui-field args "model") context)
    (ui-row (or session (ui-field args "id"))
      (if session (string-append "  " (ui-field args "message")) ""))
    (if cwd (ui-style "muted" cwd) (ui-column))
    (if full
        (ui-column (if session (ui-column) (ui-field args "message")) result
          (failure "error" "Failed: ") (failure "save" "Save failed: ")
          (failure "cleanup" "Cleanup failed: ")
          (if settlement
              (apply ui-column (map (lambda (item) (ui-style "error" (string-append "Rejected steering: " item)))
                                    (ui-field settlement "rejected")))
              (ui-column)))
        (ui-column))))

(define (tool-card event)
  (if (equal? (ui-field event "label") "worker")
      (worker-card event (ui-field event "arguments") (ui-field event "result")
        (equal? (ui-field event "mode") "full"))
      (ui-column (call-card event) "")))

(define (call-card event)
  (define args (ui-field event "arguments"))
  (define label (ui-field event "label"))
  (cond ((delegation-tool? label) (delegation-card event args))
        ((legacy-delegation? label) (legacy-delegation-card event args))
        ((ui-field args "commands") (launch-card event (ui-field args "commands")))
        (else (command-card event))))

(define (legacy-delegation? label)
  (or (equal? label "subagents") (ui-prefix label "subagents ")))

(define (delegation-tool? label)
  (and (ui-prefix label "subagents_")
       (member (car (ui-split label " "))
         '("subagents_spawn" "subagents_list" "subagents_steer" "subagents_terminate"))))

(define (delegation-detail event args)
  (define label (ui-field event "label"))
  (define cwd (ui-field args "cwd"))
  (define phase (ui-field args "phase"))
  (define role (ui-field args "role"))
  (cond ((ui-prefix label "subagents_list") "")
        ((and (ui-prefix label "subagents_spawn") role phase)
         (string-append role "  Phase " phase (if cwd (string-append "  " cwd) "")))
        (else (or (ui-field args "id") (ui-field event "raw")))))

(define (first-line text)
  (define lines (ui-split text "\n"))
  (if (null? (cdr lines)) text (string-append (car lines) " …")))

(define (tool-state event)
  (cond ((not (ui-field event "result")) "running")
        ((ui-field event "failed") "error")
        (else "success")))

(define (delegation-card event args)
  (define label (ui-field event "label"))
  (define result (ui-field event "result"))
  (define message (ui-field args "message"))
  (define full (equal? (ui-field event "mode") "full"))
  (ui-column
    (tool-row (tool-state event) label (delegation-detail event args) (ui-field event "elapsed"))
    (if message (if full message (first-line message)) (ui-column))
    (cond ((not result) (ui-column))
          ((ui-field event "failed") (ui-style "error" result))
          (full result)
          (else (ui-style "muted" (first-line result))))))

(define (delegation-row event args)
  (define result (ui-field event "result"))
  (ui-row (ui-style "accent" "Subagent ") (or (ui-field args "role") (ui-field args "id") (ui-field args "action") "") "  "
    (car (ui-split (if result (car (ui-split result ": /")) (or (ui-field args "action") "")) "\n"))))

(define (legacy-delegation-card event args)
  (ui-column (delegation-row event args)
    (if (equal? (ui-field event "mode") "full") (or (ui-field args "message") "") (ui-column))))

(define (command-card event)
  (define args (ui-field event "arguments"))
  (define label (ui-field event "label"))
  (define result (ui-field event "result"))
  (define full (equal? (ui-field event "mode") "full"))
  (define command (ui-field args "command"))
  (define shell (and result (equal? label "shell") (ui-json result)))
  (define source (ui-field args "source"))
  (define time (ui-field event "elapsed"))
  (define state (tool-state event))
  (define paths (or (and source (ui-field args "paths")) '()))
  (ui-column
    (cond
      (command (source-row state label "shell" command time))
      (source
        (ui-column (tool-row state label "" time)
          (apply ui-column (operation-rows event 0 "read" "text" paths))
          (operation-row event (length paths) "script" "scheme" source)))
      (else (tool-row state label
              (or (ui-field args "action") (ui-field args "path") (ui-field args "query") (ui-field event "raw")) time)))
    (if (and full (ui-field args "edits")) (ui-highlight "json" (ui-field event "raw")) (ui-column))
    (if (and full result)
      (ui-column (ui-style "muted" "  ── Result")
        (if shell (ui-column (string-append "  Exit " (or (ui-field shell "status") "signal"))
                             (ui-field shell "stdout") (ui-style "error" (ui-field shell "stderr"))) result))
      (ui-column))))
