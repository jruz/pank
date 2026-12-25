(configure-messenger! messenger-directory)

(for-each (lambda (name) (on name messenger-event))
  '("session_start" "session_end" "turn_start" "turn_end" "message"
    "request_accepted" "tool_end" "peer_message"))

(register-tool "messenger" messenger-description messenger-parameters messenger-tool)
