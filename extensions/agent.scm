(define (schedule calls messages)
  (if (equal? calls "0") "steer" "first"))

(define (after-round calls messages)
  (if (and (equal? calls "0") (equal? messages "0")) "finish" "continue"))

(define (agent-instructions omitted prompt)
  (string-append "Never display credentials.\n\n" prompt))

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
      "\"phase\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"Phase number in PLAN.md\"},"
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
     (let* ((phase (string->number (field "/phase")))
            (directory (if (json-fields? raw "role phase cwd") (field "/cwd") "\".\"")))
       (if (and (int? phase) (> phase 0) (not (equal? directory "null")))
           (string-append "{\"action\":\"spawn\",\"role\":" (field "/role")
             ",\"message\":" (json-string (phase-assignment (number->string phase)))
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
           "\"background_start\",\"background_list\",\"background_status\",\"background_stop\"")
          ((equal? (json-text name) "read_session") "\"sessions_read\"")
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
  (string-append "{\"op\":\"launch\",\"request\":" args ",\"mode\":" (json-string mode) "}"))

(define (job-launch-with-timeout commands mode timeout)
  (job-launch-request (string-append "{\"commands\":" commands ",\"timeout\":" timeout "}") mode))

(define (job-launch commands mode)
  (job-launch-request (string-append "{\"commands\":" commands "}") mode))

(define (job-requires-delivery mode) (if (equal? mode "report") "false" "true"))

(define (job-command route args)
  (cond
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

(define (job-command-line item index view limit)
  (define state (json-at item "/state"))
  (define kind (json-text (json-at state "/kind")))
  (define output (cond ((equal? view 'list) "")
                       ((equal? kind "launch_failed") (json-text (json-at state "/reason")))
                       (else (json-text (json-at item "/output")))))
  (define size (string-length output))
  (string-append (number->string index) ". " (job-state state kind view) " — " (json-text (json-at item "/command"))
                 (if (= size 0) "" "\n")
                 (if (equal? view 'notice) (string-last-chars output limit) output)))

(define (job-row row view)
  (define commands (json-items (json-at row "/commands")))
  (define limit (if (= (length commands) 1) 2048 1024))
  (define (lines items index)
    (if (null? items) '()
        (cons (job-command-line (car items) index view limit) (lines (cdr items) (+ index 1)))))
  (define heading (cond ((equal? view 'list) "\n")
                        ((equal? view 'launch) "\n\n")
                        ((equal? (json-at row "/active") "true") " running\n\n")
                        (else " finished\n\n")))
  (string-append "Background job " (json-at row "/id") heading (string-join (lines commands 1) "\n")))

(define (job-feedback event)
  (define (field path) (json-at event path))
  (define (has path) (not (equal? (field path) "null")))
  (cond
    ((has "/missing") (string-append "unknown background job: " (field "/missing")))
    ((has "/stopping") (string-append "background job already stopping: " (field "/stopping")))
    ((has "/stopped") (string-append "Stopped background job " (field "/stopped")))
    ((has "/empty") "Expected at least one command")
    ((has "/bytes") (string-append "Command must be 1-" (field "/bytes") " bytes"))
    ((has "/launch") (string-append (job-row (field "/launch") 'launch)
                                   "\n\nYou will receive a message when all commands finish."))
    ((has "/status") (job-row (field "/status") 'status))
    ((has "/rows/0") (string-join (map (lambda (row) (job-row row 'list)) (json-items (field "/rows"))) "\n\n"))
    ((equal? (field "/include_completed") "true") "No background jobs.")
    (else "No active background jobs.")))

(define (job-complete row mode)
  (define text (json-string (job-row row 'notice)))
  (string-append "{\"ui\":" text ",\"model\":" text "}"))
