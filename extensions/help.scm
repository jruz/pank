(define shortcuts
  '(("Any view"
     ("Ctrl+1" "Show or hide main tools")
     ("Ctrl+2" "Show or hide subagent tools")
     ("Alt+O" "Show main tools or return to chat")
     ("Ctrl+P" "Next model preset")
     ("Shift+Tab" "Next thinking level")
     ("Alt+M" "Toggle mouse capture")
     ("Ctrl+C" "Cancel the reply, or exit when pressed twice while idle"))
    ("Chat"
     ("Ctrl+Space" "Open the command palette")
     ("?" "Open this help from an empty draft")
     ("Enter, Tab" "Accept a highlighted command or file")
     ("Enter" "Send, or steer a running reply")
     ("Shift+Enter, Ctrl+J" "Insert a new line")
     ("Esc" "Interrupt, then stop background jobs or subagents")
     ("PgUp, PgDn" "Scroll the conversation")
     ("Ctrl+Home, Ctrl+End" "Jump to the oldest or latest message")
     ("Click the scroll label" "Jump to the latest message")
     ("Alt+PgUp, Alt+PgDn" "Scroll notifications"))
    ("Draft"
     ("Ctrl+A, Ctrl+E" "Move to the line start or end")
     ("Alt+B, Alt+F" "Move one word left or right")
     ("Ctrl+W, Alt+D" "Delete the word to the left or right")
     ("Ctrl+U, Ctrl+K" "Delete to the line start or end")
     ("Ctrl+Y" "Paste the last deletion"))
    ("Main tools and subagents"
     ("?" "Open this help")
     ("Ctrl+O" "Show or hide output")
     ("Up, Down, PgUp, PgDn" "Scroll")
     ("Home, End" "Jump to the top or bottom")
     ("Esc" "Return to chat"))
    ("Context manager"
     ("Up, Down, PgUp, PgDn" "Select a turn")
     ("Home, End" "Select the first or last turn")
     ("Space, Enter" "Omit or restore the turn")
     ("Esc" "Return to chat"))
    ("Session picker"
     ("Any text" "Filter by message or session ID")
     ("Ctrl+W, Ctrl+U" "Delete a word or the whole filter")
     ("Up, Down, PgUp, PgDn" "Select a session")
     ("Home, End" "Select the newest or oldest session")
     ("Enter" "Open the session")
     ("Esc" "Keep the current session"))
    ("Help"
     ("Up, Down, PgUp, PgDn" "Scroll")
     ("Home, End" "Jump to the top or bottom")
     ("Esc" "Return to the previous view"))))

(define key-column 24)

(define (help-view) " Help · Keyboard shortcuts \n ↑↓ scroll · Esc back \nNo shortcuts\n2 1")

(define (pad text width)
  (string-append text (make-string (max 0 (- width (string-length text))) #\space)))

(define (shortcut-row shortcut)
  (ui-row "  " (ui-style "accent" (pad (car shortcut) key-column)) (cadr shortcut)))

(define (view-section section)
  (ui-column (ui-style "bold" (car section))
    (apply ui-column (map shortcut-row (cdr section)))
    ""))

(define (help-card) (apply ui-column (map view-section shortcuts)))
