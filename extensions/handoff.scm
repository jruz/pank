;; No extra model requests until a person explicitly chooses /handoff or /continue.
(define (handoff action)
  (cond
    ((equal? action "/handoff")
     "Update PLAN.md with progress, tests, decisions, risks and next steps for a fresh session. Preserve existing work. Do not copy secrets. Stop after verifying the handoff.")
    ((equal? action "/continue") "Read PLAN.md and continue the plan. Follow AGENTS.md.")
    (else #f)))
