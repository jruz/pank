(define (schedule calls messages)
  (if (equal? calls "0") "steer" "first"))

(define (after-round calls messages)
  (if (and (equal? calls "0") (equal? messages "0")) "finish" "continue"))

(define (agent-instructions omitted prompt)
  (string-append "Never display credentials.\n"
    "Compacting context or changing turn selection invalidates the cached prefix from the first change. "
    "Prefer appending normally; use compact_context when available and tool history consumes the budget.\n\n" prompt))

(define (job-notice report) report)

(define (worker-rejections messages i text)
  (let ((item (json-at messages (string-append "/" (number->string i)))))
    (if (equal? item "null") text
        (worker-rejections messages (+ i 1)
          (string-append text (if (= i 0) " Rejected steering: " "; ") (json-text item))))))

(define (worker-shutdown id messages role)
  (string-append "Subagent " id " (" role "):" (worker-rejections messages 0 "")))

(define (worker-failure event)
  (define kind (json-text (json-at event "/failure/kind")))
  (define reason (json-text (json-at event "/failure/reason")))
  (string-append "Subagent " (json-text (json-at event "/id")) ": "
    (cond ((equal? kind "notice") "agent.scm: worker-notice: ")
          ((equal? kind "shutdown") "agent.scm: worker-shutdown: ")
          ((equal? kind "task") "Notification task failed: "))
    reason))

(define (worker-notice event)
  (define settlement (json-at event "/settlement"))
  (define (field path) (json-at settlement path))
  (define (text path) (json-text (field path)))
  (define (failure path label)
    (if (equal? (field path) "null") "" (string-append label (text path) ". ")))
  (define outcome (text "/outcome"))
  (if (and (equal? (field "/resuming") "true") (equal? outcome "completed")) #f
      (string-append "Subagent " (text "/id") " (" (text "/role") "): "
        (failure "/save/Err" "Save failed: ") (failure "/cleanup/Err" "Cleanup failed: ")
        (cond ((equal? outcome "failed") (string-append "failed: " (text "/error")))
              (else (json-text (json-at event "/output")))))))

(define (delegation-tool name description properties required)
  (string-append "{\"type\":\"function\",\"strict\":false,\"name\":" (json-string name)
    ",\"description\":" (json-string description)
    ",\"parameters\":{\"type\":\"object\",\"properties\":{" properties "},\"required\":[" required
    "],\"additionalProperties\":false}}"))

(define (delegation-schema-with-limit roles limit)
  (define id "\"id\":{\"type\":\"string\",\"format\":\"uuid\",\"description\":\"Subagent session UUID\"}")
  (define spawn (delegation-tool "subagents_spawn"
    "Spawn a subagent for a PLAN.md phase in its working directory.\nReturns its session UUID.\nYou will receive a message when the subagent finishes."
    (string-append
      "\"cwd\":{\"type\":\"string\",\"minLength\":1,\"description\":\"Working directory, absolute or relative to the parent workspace. Omit to use the parent workspace.\"},"
      "\"phase\":{\"anyOf\":[{\"type\":\"integer\",\"minimum\":1},{\"type\":\"string\",\"pattern\":\"^[1-9][0-9]*([.][1-9][0-9]*)?$\"}],\"description\":\"PLAN.md phase. Use 2 or a quoted parallel phase like 2.2 or 2.10.\"},"
      "\"role\":{\"type\":\"string\",\"enum\":" roles "}") "\"phase\",\"role\""))
  (define roster (delegation-tool "subagents_list"
    "List current subagents with their session UUIDs, roles, states and working directories." "" ""))
  (define steer (delegation-tool "subagents_steer" "Send a message to a subagent in the same session."
    (string-append id ",\"message\":{\"type\":\"string\",\"description\":\"Message to the subagent\",\"minLength\":1,\"maxLength\":"
      (number->string limit) "}") "\"id\",\"message\""))
  (define terminate (delegation-tool "subagents_terminate"
    "Terminate a subagent and stop its background jobs.\nThe subagent is removed from the roster and cannot be resumed or steered.\nSaved messages and tool calls remain readable with the session UUID."
    id "\"id\""))
  (string-append "{\"limit\":" (number->string limit) ",\"tools\":["
    (string-join (list spawn roster steer terminate) ",") "]}"))

(define (delegation-schema roles)
  (delegation-schema-with-limit roles 16000))

(define (phase-assignment phase) (string-append "Phase " phase))

(define (delegation-request name raw)
  (define (field key) (json-at raw key))
  (cond
    ((and (equal? name "subagents_spawn")
          (or (json-fields? raw "role phase") (json-fields? raw "role phase cwd")))
     (let* ((raw-phase (field "/phase"))
            (phase (if (equal? (substring raw-phase 0 1) "\"") (json-text raw-phase) raw-phase))
            (directory (if (json-fields? raw "role phase cwd") (field "/cwd") "\".\"")))
       (if (and (not (equal? directory "null")))
           (string-append "{\"action\":\"spawn\",\"role\":" (field "/role")
             ",\"message\":" (json-string (phase-assignment (plan-phase phase)))
             ",\"cwd\":" directory "}")
           "")))
    ((and (equal? name "subagents_list") (json-fields? raw ""))
     "{\"action\":\"list\"}")
    ((and (equal? name "subagents_steer") (json-fields? raw "id message"))
     (string-append "{\"action\":\"steer\",\"id\":" (field "/id") ",\"message\":" (field "/message") "}"))
    ((and (equal? name "subagents_terminate") (json-fields? raw "id"))
     (string-append "{\"action\":\"close\",\"id\":" (field "/id") "}"))
    (else "")))

(define (roster-entry row)
  (define (text key) (json-text (json-at row key)))
  (define state (text "/state"))
  (define label (cond ((equal? state "ready") "Ready for review")
                      ((equal? state "running") "Running")
                      ((equal? state "settling") "Finishing")
                      (else "Failed")))
  (string-append (text "/session") " (" (text "/role") ") — " label "\ncwd: " (text "/cwd")))

(define (delegation-result name raw args)
  (cond
    ((equal? name "subagents_list")
     (let ((rows (json-items raw)))
       (if (null? rows) "No subagents." (string-join (map roster-entry rows) "\n\n"))))
    ((equal? name "subagents_spawn")
     (string-append "Subagent " raw " (" (json-text (json-at args "/role")) ") started."))
    ((equal? name "subagents_steer") (string-append "Message queued for subagent " raw "."))
    ((equal? name "subagents_terminate") (string-append "Subagent " raw " terminated."))
    (else (error "Unknown subagent action"))))

(define (role-tools names)
  (define (expand name)
    (cond ((equal? (json-text name) "background")
           "\"background_start\",\"background_list\",\"background_status\",\"background_stop\",\"bash_input\"")
          (else name)))
  (string-append "[" (string-join (map expand (json-items names)) ",") "]"))

(define (job-request arguments running) arguments)

(define (job-message text)
  (string-append "{\"op\":\"notice\",\"text\":" (json-string text) "}"))

(define (job-target op raw)
  (let ((id (string->number raw)))
    (if (and id (integer? id) (> id 0))
        (string-append "{\"op\":\"" op "\",\"id\":" (number->string id) "}")
        (job-message "Usage: /job N or /stop-job N"))))

(define (command-timeout) "60")

(define (job-launch-request args mode)
  (string-append "{\"op\":\"launch\",\"interval_ms\":5000,\"request\":" args ",\"mode\":" (json-string mode) "}"))

(define (job-launch-with-timeout commands mode timeout)
  (job-launch-request (string-append "{\"commands\":" commands ",\"timeout\":" timeout "}") mode))

(define (job-launch commands mode)
  (job-launch-request (string-append "{\"commands\":" commands "}") mode))

(define (job-requires-delivery mode) (if (equal? mode "report") "false" "true"))

(define credential-prompt "(?i)pass[ _-]?(?:word|phrase|code|wd)|credential|secret|token|(?:api|access|private|security|recovery)[ _-]?key|one[ -]?time|(?:verification|security|recovery|auth(?:entication)?|backup)[ _-]?code|user[ _-]?name|\\b(?:login|pin|otp|2fa|mfa|totp)\\b")

(define (job-command route args)
  (cond
    ((and (equal? route "bash_input") (json-fields? args "id number line"))
     (string-append "{\"op\":\"input\",\"id\":" (json-at args "/id")
                    ",\"number\":" (json-at args "/number") ",\"line\":" (json-at args "/line")
                    ",\"blocked\":" (json-string credential-prompt) "}"))
    ((or (equal? route "jobs") (and (equal? route "background_list") (json-fields? args "")))
     "{\"op\":\"snapshot\",\"include_completed\":false}")
    ((and (equal? route "background_list") (json-fields? args "include_completed"))
     (string-append "{\"op\":\"snapshot\",\"include_completed\":" (json-at args "/include_completed") "}"))
    ((equal? route "job") (job-target "inspect" args))
    ((equal? route "stop-job") (job-target "cancel" args))
    ((and (equal? route "background_status") (json-fields? args "id")) (job-target "inspect" (json-at args "/id")))
    ((and (equal? route "background_stop") (json-fields? args "id")) (job-target "cancel" (json-at args "/id")))
    ((and (equal? route "background_start")
          (or (json-fields? args "commands") (json-fields? args "commands timeout")))
     (job-launch-request args "report"))
    (else (job-message "Invalid background arguments"))))

(define (job-duration millis)
  (define seconds (quotient millis 1000))
  (define minutes (quotient seconds 60))
  (define tenths (quotient (+ millis 50) 100))
  (if (< seconds 60)
      (string-append (number->string (quotient tenths 10)) "." (number->string (modulo tenths 10)) "s")
      (string-append (if (< minutes 60) "" (string-append (number->string (quotient minutes 60)) "h "))
                     (number->string (modulo minutes 60)) "m " (number->string (modulo seconds 60)) "s")))

(define (job-state state kind view)
  (cond
    ((equal? kind "running") (if (equal? view 'launch) "Started" "Running"))
    ((equal? kind "stopped") "Stopped")
    ((equal? kind "launch_failed") "Launch failed")
    ((equal? kind "failed") (json-text (json-at state "/reason")))
    ((equal? kind "interrupted") (string-append "Interrupted (" (json-text (json-at state "/signal")) ")"))
    ((equal? kind "exited")
     (string-append "Exited (" (json-at state "/code") ") ("
                    (job-duration (string->number (json-at state "/millis"))) ")"))))

(define (job-alert kind ref line) (string-append ref " " kind ": " line))

(define job-errors "(?i)error(?:\\[E[0-9]+\\]| TS[0-9]+|:| )|warning:|--> |panicked at|assertion|expected:|received:|^ *(?:left|right):|^ *[0-9]+[)] .*:[0-9]+|^ *[❯›]|FAIL(?:ED|URE)?\\b|[✘×]|spec\\.[jt]s:|test\\.[jt]s:|fatal:|CONFLICT|rejected|could not apply|builder for|failed to build|last [0-9]+ log lines|trace:")

(define (log-reference args)
  (if (and (>= (string-length args) 6) (equal? (substring args 0 6) "job://")) args (string-append "job://" args)))
(define (log-errors) job-errors)
(define (log-heading path cursor editing query message)
  (string-append path (if (equal? cursor "") "  FOLLOW" (string-append "  line " cursor))
    (if (equal? editing "true") (string-append "  /" query) "  / search  n/N match  e/E error  f follow  y copy  x stop  q close") "  " message))
(define (log-key key editing)
  (cond
    ((equal? editing "true") (cond ((equal? key "Esc") "cancel") ((equal? key "Enter") "find") ((equal? key "Backspace") "delete") ((= 1 (string-length key)) "insert") (else "ignore")))
    ((member key '("q" "Esc")) "close")
    ((member key '("Up" "k")) "up") ((member key '("Down" "j")) "down")
    ((equal? key "f") "follow") ((equal? key "/") "search")
    ((equal? key "n") "find") ((equal? key "N") "previous")
    ((equal? key "e") "error") ((equal? key "E") "prior-error")
    ((equal? key "x") "stop") ((equal? key "y") "copy") (else "ignore")))

(define (job-summary-rules)
  (string-append "{\"context\":2,\"diagnostics\":" (json-string job-errors)
                 ",\"passed\":" (json-string "(^test .* \\.\\.\\. ok$|^ *[✓✔])")
                 ",\"totals\":" (json-string "(?i)test result:|[0-9]+ (passed|failed|skipped)") "}"))

(define (job-summary sample)
  (define (field name) (json-text (json-at sample name)))
  (define head (field "/head"))
  (define passed (json-at sample "/passed"))
  (string-append (field "/gap")
    (if (<= (string->number (json-at sample "/size")) 2048) head
        (if (equal? passed "0")
            (string-append (substring head 0 300) "\n…\n" (field "/counts") (field "/errors") "…\n" (field "/tail"))
            (string-append passed " passing tests\n" (field "/counts") (field "/errors"))))))

(define (shell-result row) (job-command-line (car (json-items (json-at row "/commands"))) 'shell))

(define (job-command-line item view)
  (define state (json-at item "/state"))
  (define kind (json-text (json-at state "/kind")))
  (define output (cond ((equal? view 'list) "")
                       ((equal? kind "launch_failed") (json-text (json-at state "/reason")))
                       ((not (equal? (json-at item "/summary") "null")) (json-text (json-at item "/summary")))
                       (else (json-text (json-at item "/output")))))
  (define size (string-length output))
  (string-append (json-at item "/number") ". " (job-state state kind view) " — " (json-text (json-at item "/command"))
                 "  [" (json-text (json-at item "/ref")) "]"
                 (if (or (equal? kind "exited") (equal? view 'launch)) ""
                     (string-append " (" (job-duration (string->number (json-at item "/elapsed"))) ")"))
                 (if (= size 0) "" "\n") output))

(define (job-row row view)
  (define commands (json-items (json-at row "/commands")))
  (define lines (map (lambda (item) (job-command-line item view)) commands))
  (define heading (cond ((equal? view 'list) "\n")
                        ((equal? view 'launch) "\n\n")
                        ((equal? (json-at row "/active") "true") " running\n\n")
                        (else " finished\n\n")))
  (string-append "Background job " (json-at row "/id") heading (string-join lines "\n")))

(define (job-feedback event)
  (define (field path) (json-at event path))
  (define (has path) (not (equal? (field path) "null")))
  (cond
    ((has "/sent") (string-append "Sent one line to job://" (field "/sent") "/" (field "/number")))
    ((has "/missing") (string-append "unknown background job: " (field "/missing")))
    ((has "/stopping") (string-append "background job already stopping: " (field "/stopping")))
    ((has "/stopped") (string-append "Stopped background job " (field "/stopped")))
    ((has "/empty") "Expected at least one command")
    ((has "/bytes") (string-append "Command must be 1-" (field "/bytes") " bytes"))
    ((has "/launch") (string-append (job-row (field "/launch") 'launch)
                                   (if (has "/rejected/0")
                                       (string-append "\n" (string-join (map json-text (json-items (field "/rejected"))) "\n"))
                                       "")
                                   "\n\nYou will receive a message when all commands finish."))
    ((has "/status") (job-row (field "/status") 'status))
    ((has "/rows/0") (string-join (map (lambda (row) (job-row row 'list)) (json-items (field "/rows"))) "\n\n"))
    ((equal? (field "/include_completed") "true") "No background jobs.")
    (else "No active background jobs.")))

(define (job-complete row mode)
  (define text (json-string (job-row row 'notice)))
  (string-append "{\"ui\":" text ",\"model\":" text "}"))
