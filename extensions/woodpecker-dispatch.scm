(configure-woodpecker! woodpecker-poll woodpecker-retries)

(for-each (lambda (name) (on name woodpecker-event))
  '("session_start" "session_end" "turn_start" "turn_end" "tool_end" "response" "timer"))

(register-tool "woodpecker_watch" woodpecker-watch-description woodpecker-target-parameters woodpecker-watch)
(register-tool "woodpecker_unwatch" woodpecker-unwatch-description woodpecker-target-parameters woodpecker-unwatch)
(register-tool "woodpecker_status" woodpecker-status-description woodpecker-status-parameters woodpecker-status)
