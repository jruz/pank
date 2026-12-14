(define (handoff action)
  (cond
    ((equal? action "/handoff")
     "Update PLAN.md with progress, tests, decisions, risks and next steps for a fresh session. Preserve existing work. Do not copy secrets. Stop after verifying the handoff.")
    ((equal? action "/continue") "Read PLAN.md and continue the plan. Follow AGENTS.md.")
    (else #f)))

(define (session-workflow command pending facts empty)
  (cond
    ((equal? command "/handoff") "prompt")
    ((not (equal? command "/continue")) (base-workflow command))
    ((equal? pending "true") "notice Finish pending messages before /continue.")
    ((not (equal? (json-at facts "/plan/state") "\"ready\"")) "notice Need a readable, nonempty PLAN.md. Session unchanged.")
    ((equal? empty "true") "fresh")
    (else "checkpoint")))
