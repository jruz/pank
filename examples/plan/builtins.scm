(define (route-command name args)
  (if (and (equal? args "") (member name '("/handoff" "/continue"))) "workflow" (base-command name args)))
