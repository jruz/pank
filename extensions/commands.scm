;; Match whole commands only. #f delegates to Pank. Strings starting with /
;; are aliases of native commands. Other strings are local notices.
(define (handle-command command)
  (cond
    ((or (equal? command "/clear") (equal? command "/clw")) "/new")
    ((equal? command "/help")
     (string-append
       "Sessions: /new  /clear  /clw  /sessions  /resume [id]\n"
       "Instructions: /instructions  /reload\n"
       "Context: /context  /omit N  /restore N  /usage  /cache\n"
       "Plan: /handoff (update PLAN.md)  /continue (fresh session from PLAN.md)\n"
       "Jobs: /jobs  /job N  /stop-job N\n"
       "Review: /review (send staged diff only to an isolated reviewer)\n"
       "Display: /toggle-tools (Alt+O)  /preview running\n"
       "Enter sends or queues. Shift+Enter or Ctrl+J adds a line. Ctrl+C cancels or exits."))
    (else #f)))
