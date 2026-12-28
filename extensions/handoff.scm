(define (base-workflow command)
  (cond
    ((equal? command "/compact") "compact")
    ((equal? command "/handoff") "handoff")
    ((equal? command "new") "reset")
    ((equal? command "sessions") "list")
    ((equal? command "pick") "pick")
    ((equal? command "reference") "reference")
    ((equal? command "resume") "resume")
    (else "notice Unknown session workflow. Session unchanged.")))
(define (session-workflow command pending facts empty)
  (if (and (equal? command "/compact") (equal? empty "true"))
      "notice Nothing to compact yet."
      (base-workflow command)))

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

(define provider-context-actions
  '(("openai" "edit" "fresh") ("codex" "edit" "fresh") ("deepseek" "edit" "fresh")
    ("agy" "edit" "fresh") ("claude-agent" "fresh")))

(define model-context-actions
  '(("claude-agent/claude-opus-5-6" "fresh")))

(define (context-support provider model action)
  (define rules (or (assoc (string-append provider "/" model) model-context-actions)
                    (assoc provider provider-context-actions)))
  (cond
    ((not rules)
     (string-append provider "/" model " does not declare its context support. Add " provider
       " to provider-context-actions in handoff.scm."))
    ((member action (cdr rules)) #f)
    (else (string-append provider "/" model " does not support "
            (if (equal? action "edit") "manual history edits." "fresh contexts.")))))

(define (subagent-row worker)
  (string-append "- " (ui-field worker "session") " " (ui-field worker "role")
    " (" (ui-field worker "state") ") in " (ui-field worker "cwd") ": "
    (ui-field worker "message")))

(define (context-handoff raw)
  (define facts (ui-json raw))
  (define note (ui-field facts "note"))
  (define session (ui-field facts "session"))
  (define subagents (ui-field facts "subagents"))
  (define jobs (ui-field facts "jobs"))
  (string-append
    "Continue the current task automatically from the restored conversation. "
    (if session (string-append "Use sessions_read with turn and tools:true only for missing tool details from session " session ".") "")
    (if note (string-append "\nAdditional facts: " note) "")
    "\nCurrent runtime state supersedes earlier reports. Do not relaunch existing work."
    "\nSubagents:" (if (null? subagents) " none"
                       (string-append "\n" (string-join (map subagent-row subagents) "\n")))
    "\nRunning job IDs: " (if (null? jobs) "none" (string-join jobs ", "))))

(define (context-projection raw)
  (string-append "{\"roles\":[\"user\",\"assistant\"],\"message\":"
    (json-string (context-handoff raw)) "}"))

(define (agent-action kind text)
  (if (and (not (equal? kind "continuation")) (equal? text "/handoff")) "handoff" #f))
