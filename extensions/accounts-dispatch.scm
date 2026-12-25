(configure-accounts! account-follow-up)

(for-each (lambda (name) (on name account-event))
  '("session_start" "turn_start" "command"))
