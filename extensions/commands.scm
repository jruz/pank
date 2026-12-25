(define (messenger-peer-row session peer)
  (define failure (ui-field peer "error"))
  (string-append "\n  " (ui-field peer "id") "  "
    (if failure
        (string-append "unreachable: " failure)
        (string-append (ui-field peer "status") "  " (ui-field peer "projectPath")))
    (if (equal? (ui-field peer "id") session) "  (this session)" "")))

(define (messenger-status status)
  (define session (ui-field status "session"))
  (define directory (ui-field status "directory"))
  (define peers (peer-list directory))
  (define self (filter (lambda (peer) (equal? (ui-field peer "id") session)) peers))
  (define (count name) (string-append (ui-field status name) " " name))
  (string-append "Messenger: " (if (null? self) "offline" "online") " in " directory
    "\nMailbox: " (count "unread") ", " (count "received") ", " (count "sent") ", " (count "acknowledged")
    "\nSessions:" (if (null? peers) " none"
      (apply string-append (map (lambda (peer) (messenger-peer-row session peer)) peers)))
    "\nRecent:" (if (null? (ui-field status "recent")) " none"
      (apply string-append
        (map (lambda (row) (string-append "\n  " row)) (ui-field status "recent"))))))

(define (messenger-report)
  (define status (ui-field (ui-field (ui-snapshot) "extensions") "messenger"))
  (if status (messenger-status status) "Messenger has not started."))

;; Match whole commands only. #f delegates to Pank. Strings starting with /
;; are aliases of native commands. Other strings are local notices.
(define (base-alias command)
  (cond
    ((or (equal? command "/clear") (equal? command "/clw")) "/new")
    ((equal? command "/continue") "/resume")
    ((equal? command "/messenger") (messenger-report))
    ((equal? command "/help")
     (string-append
       "Shortcuts: ? on an empty draft or in tool views\n"
       "Sessions: /new  /clear  /clw  /sessions  /resume [id[@entry]]  /continue  /handoff\n"
       "Instructions: /instructions  /reload\n"
       "Context: /context  /omit N  /restore N  /usage  /cache\n"
       "Messages between sessions: /messenger\n"
       "Jobs: /jobs  /job N  /stop-job N\n"
       "Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest  Alt+PgUp/PgDn messages\n"
       "Mouse: Drag selects and copies. Wheel scrolls. Shift+drag selects natively. Alt+M toggles capture.\n"
       "Tools: Alt+O toggle  Ctrl+1 main  Ctrl+2 subagents  Ctrl+O output  /tools 0|1|2  Esc close\n"
       "Model: Ctrl+P next preset  Shift+Tab next supported thinking level\n"
       "Logs: run pank logs in a shell for their location and detail levels\n"
       "Edit: Ctrl+A/E line start/end  Alt+B/F word left/right  Ctrl+W and Alt+D delete a word  Ctrl+U/K delete to line start/end  Ctrl+Y paste\n"
       "Enter sends or steers. Shift+Enter or Ctrl+J adds a line. Esc cancels. Esc twice stops background jobs. Press twice while idle to exit."))
    (else #f)))
(define (handle-command command) (base-alias command))
