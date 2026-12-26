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
                     ". Include relevant job IDs and their purpose. These jobs survive handoff. Inspect them with background list or status before restarting anything.")))

(define (reference-prompt id message)
  (string-append "Read saved session " id " with read_session before anything else. "
    "It is an earlier conversation in this project. Read its pages until you know its goal, decisions and state."
    (if (equal? message "") " Then summarize where it stands in a few lines and wait for my next message."
        (string-append "\n\n" message))))

(define (agent-action kind text)
  (if (and (not (equal? kind "continuation")) (equal? text "/handoff")) "handoff" #f))
