(define (setting-text settings key)
  (define setting (ui-field settings key))
  (if setting (string-append (ui-field setting "value") " (" (ui-field setting "source") ")")
      "unspecified"))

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

(define (roster-entry agent)
  (define cwd (ui-field agent "cwd"))
  (string-append (ui-field agent "role") "  ·  " (ui-field agent "message")
    "  ·  " (ui-field agent "state")
    "\n  " (or (ui-field agent "session") (ui-field agent "id"))
    (if cwd (string-append "\n  " cwd) "")))

(define (subagent-report raw)
  (define agents (ui-json raw))
  (if (null? agents) "No subagents."
      (string-append "Subagents:\n" (string-join (map roster-entry agents) "\n"))))

(define (woodpecker-ago time)
  (define now (ui-field (ui-snapshot) "time"))
  (string-append (number->string (max 0 (- (string->number now) (string->number time)))) "s ago"))

(define (woodpecker-indent rows prefix)
  (apply string-append (map (lambda (row) (string-append prefix row)) rows)))

(define (woodpecker-watch-row watch)
  (define checked (ui-field watch "checked"))
  (string-append (ui-field watch "label") "  " (ui-field watch "state")
    (if checked (string-append "  checked " (woodpecker-ago checked)) "")
    (woodpecker-indent (ui-field watch "pipelines") "\n    ")))

(define (woodpecker-recent-row row)
  (string-append (woodpecker-ago (ui-field row "time")) "  " (ui-field row "text")))

(define (woodpecker-report)
  (define status (ui-field (ui-field (ui-snapshot) "extensions") "woodpecker"))
  (define watches (if status (ui-field status "watches") '()))
  (define recent (if status (ui-field status "recent") '()))
  (string-append "Woodpecker watches:"
    (if (null? watches) " none" (woodpecker-indent (map woodpecker-watch-row watches) "\n  "))
    "\nRecent:"
    (if (null? recent) " none" (woodpecker-indent (map woodpecker-recent-row recent) "\n  "))))

;; Match whole commands only. #f delegates to Pank. Strings starting with /
;; are aliases of native commands. Other strings are local notices.
(define (base-alias command)
  (cond
    ((or (equal? command "/clear") (equal? command "/clw")) "/new")
    ((equal? command "/reference-this")
     (string-append "/reference " (ui-field (ui-field (ui-snapshot) "session") "id")))
    ((equal? command "/messenger") (messenger-report))
    ((equal? command "/woodpecker") (woodpecker-report))
    ((equal? command "/config")
     (let* ((facts (ui-snapshot)) (model (ui-field facts "model")) (settings (ui-field model "settings")))
       (string-append "Configuration\nProvider: " (ui-field facts "provider")
         "\nModel: " (ui-field model "name")
         "\nReasoning effort: " (ui-field model "effort") " (" (or (ui-field model "effort-source") "override") ")"
         "\nReasoning summary: " (setting-text settings "reasoning-summary")
         "\nVerbosity: " (setting-text settings "verbosity")
         "\nService tier: " (setting-text settings "service-tier")
         "\nContext window: " (or (ui-field model "context") "unspecified")
         "\nMaximum context: " (or (ui-field model "maximum") "unspecified"))))
    ((equal? command "/help")
     (string-append
       "Commands: /palette or Ctrl+Space  /config  /fast (toggle Fast)\n"
       "Shortcuts: ? on an empty draft or in tool views\n"
       "Sessions: /new  /clear  /clw  /sessions  /resume [id[@entry]]  /reference [id]  /reference-this  /continue  /handoff\n"
       "Instructions: /instructions  /reload\n"
       "Context: /compact  /context  /omit N  /restore N  /usage  /cache\n"
       "Messages between sessions: /messenger\n"
       "CI watches: /woodpecker\n"
       "Codex accounts: /account [name]\n"
       "Codex models: /codex-models\n"
       "DeepSeek: /deepseek status | balance | models | endpoint [URL | reset]\n"
       "Delegation: /subagents\n"
       "Jobs: /jobs  /job N  /log N/M  /stop-job N\n"
       "Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest  Alt+PgUp/PgDn messages\n"
       "Mouse: Drag selects and copies. Wheel scrolls. Shift+drag selects natively. Alt+M toggles capture.\n"
       "Tools: Alt+O toggle  Ctrl+1 main  Ctrl+2 subagents  Ctrl+O output  /tools 0|1|2  Esc close\n"
       "Model: Ctrl+P next preset  Shift+Tab next supported thinking level\n"
       "Logs: run pank logs in a shell for their location and detail levels\n"
       "Edit: Ctrl+A/E line start/end  Alt+B/F word left/right  Ctrl+W and Alt+D delete a word  Ctrl+U/K delete to line start/end  Ctrl+Y paste\n"
       "Enter sends or steers. Shift+Enter or Ctrl+J adds a line. Esc cancels. Esc twice stops background jobs. Press twice while idle to exit."))
    (else #f)))
(define (handle-command command) (base-alias command))
