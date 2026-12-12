;; Match whole commands only. #f delegates to Pank. Strings starting with /
;; are aliases of native commands. Other strings are local notices.
(define (handle-command command)
  (cond
    ((or (equal? command "/clear") (equal? command "/clw")) "/new")
    ((equal? command "/help")
     (string-append
       "Sessions: /new  /clear  /clw  /sessions  /resume [id]\n"
       "Instructions: /instructions  /reload\n"
       "Queue: /steer sends the oldest queued message at the next model request\n"
       "Context: /context  /omit N  /restore N  /usage  /cache\n"
       "Plan: /handoff (update PLAN.md)  /continue (fresh session from PLAN.md)\n"
       "Jobs: /jobs  /job N  /stop-job N\n"
       "Review: /review (send staged diff only to an isolated reviewer)\n"
       "Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest\n"
       "Tools: Ctrl+0 chat  Ctrl+1 compact  Ctrl+2 full  /tools 0|1|2  Esc close\n"
       "Enter sends or queues. Shift+Enter or Ctrl+J adds a line. Ctrl+C cancels. Press twice while idle to exit."))
    (else #f)))
