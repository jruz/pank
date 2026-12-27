(define (base-workflow command)
  (cond
    ((equal? command "/handoff") "handoff")
    ((equal? command "new") "reset")
    ((equal? command "sessions") "list")
    ((equal? command "pick") "pick")
    ((equal? command "reference") "reference")
    ((equal? command "resume") "resume")
    (else "notice Unknown session workflow. Session unchanged.")))
(define (session-workflow command pending facts empty) (base-workflow command))

(define (handoff action)
  (cond
    ((equal? action "instructions") "To start a fresh session when necessary, announce the transition by replying with exactly /handoff and nothing else.")
    ((equal? action "summary") "Summarize this conversation for a fresh session. Return only the self-contained continuation message. Include the goal, constraints, decisions, completed work, verification, blockers and next action. Tell the next agent to continue automatically. Do not call tools or include credentials.")))

(define (summary-prompt jobs)
  (if (equal? jobs "[]") (handoff "summary")
      (string-append (handoff "summary") " Running background job IDs: " jobs
                     ". Include relevant job IDs and their purpose. These jobs survive handoff. Inspect them with background_list or background_status before restarting anything.")))

(define (recover-summary failure id reader jobs)
  (and (member failure '("protocol" "streaming" "timeout" "provider"))
       (string-append
         "The handoff summary stream failed. Read saved session " id " with " reader
         " before doing anything else. Read its pages until you know the goal, decisions and state. "
         "Ignore the final handoff summary request and any partial summary. "
         "Continue the original work automatically without requesting another handoff."
         (if (equal? jobs "[]") ""
             (string-append " Running background job IDs: " jobs
               ". Inspect them before restarting work.")))))

(define (reference-prompt id message)
  (string-append "Read saved session " id " with sessions_read before anything else. "
    "It is an earlier conversation in this project. Read its pages until you know its goal, decisions and state."
    (if (equal? message "") " Then summarize where it stands in a few lines and wait for my next message."
        (string-append "\n\n" message))))

(define preview-length 200)

(define (assignment-preview text)
  (define line (string-join (ui-split text "\n") " "))
  (if (> (string-length line) preview-length)
      (string-append (substring line 0 preview-length) "…")
      line))

(define (subagent-row worker)
  (string-append "- " (ui-field worker "session") " " (ui-field worker "role")
    " (" (ui-field worker "state") ") in " (ui-field worker "cwd") ": "
    (assignment-preview (ui-field worker "message"))))

(define (context-handoff raw)
  (define facts (ui-json raw))
  (define assignment (ui-field facts "assignment"))
  (define subagents (ui-field facts "subagents"))
  (define jobs (ui-field facts "jobs"))
  (string-append
    "Your working context reached its budget and was replaced by this message. "
    "The conversation continues and is saved in full as session " (ui-field facts "session") ". "
    "Read that session with sessions_read before anything else. "
    "Read its pages until you know the goal, decisions and state. "
    "Set turn and tools:true for the tool details of a turn. "
    "Then continue the work where it stopped without asking. "
    "Any other message you can see now is new and still needs your attention."
    (if assignment (string-append "\n\nYour original assignment:\n" assignment) "")
    (if (null? subagents) ""
        (string-append "\n\nThese subagents keep their IDs. Do not spawn them again:\n"
          (string-join (map subagent-row subagents) "\n")))
    (if (null? jobs) ""
        (string-append "\n\nRunning background job IDs: " (string-join jobs ", ")
          ". Inspect them with background_list or background_status before restarting anything."))))

(define (agent-action kind text)
  (if (and (not (equal? kind "continuation")) (equal? text "/handoff")) "handoff" #f))
