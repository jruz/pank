(define (handle-command command)
  (if (equal? command "/help")
      (string-append (base-alias command) "\nPlan: /handoff (update PLAN.md)  /continue (fresh session from PLAN.md)")
      (base-alias command)))
