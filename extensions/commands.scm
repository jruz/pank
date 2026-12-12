;; Match whole commands only. #f delegates to Pank. Strings starting with /
;; are aliases of native commands. Other strings are local notices.
(define (handle-command command)
  (cond
    ((or (equal? command "/clear") (equal? command "/clw")) "/new")
    ((equal? command "/help")
     (string-append
       "Sessions: /new  /clear  /clw  /sessions  /resume [id]\n"
       "Workers: /spawn task  /workers  /worker ID  /worker-steer ID message\n"
       "Instructions: /instructions  /reload\n"
       "Context: /context  /omit N  /restore N  /usage  /cache\n"
       "Plan: /handoff (update PLAN.md)  /continue (fresh session from PLAN.md)\n"
       "Jobs: /jobs  /job N  /stop-job N\n"
       "Review: /review (send staged diff only to an isolated reviewer)\n"
       "Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest\n"
       "Mouse: Wheel scrolls. Shift+drag selects. Alt+M toggles native selection.\n"
       "Tools: Alt+O toggle  Ctrl+0 chat  Ctrl+1 compact  Ctrl+2 full  /tools 0|1|2  Esc close\n"
       "Enter sends or steers. Shift+Enter or Ctrl+J adds a line. Esc cancels. Esc twice stops background jobs. Press twice while idle to exit."))
    (else #f)))
