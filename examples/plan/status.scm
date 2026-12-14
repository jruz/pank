(define (render-dashboard)
  (define facts (ui-snapshot))
  (define plan (ui-field (ui-field facts "extensions") "plan"))
  (define ready (and plan (equal? (ui-field plan "state") "ready")))
  (define completed (and ready (ui-field plan "completed")))
  (define total (and ready (ui-field plan "total")))
  (define pct (and ready (percent (string->number completed) (string->number total))))
  (define details (if ready (string-append (share pct) " (" completed "/" total ")") "not-available"))
  (define path (ui-field (ui-field facts "session") "path"))
  (string-append
    (usage-rows facts)
    (meter "PLAN.md: " pct "accent" details)
    (muted (pad "Hooks:" 22)) (muted "Path: ") path "\n"
    (account-row facts)))
