(define age-column 10)
(define shortest-message 12)

(define (sessions-title state filter shown total)
  (string-append " Sessions"
    (cond ((not (equal? state "ready")) "")
          ((equal? filter "") (string-append " · " total))
          (else (string-append " · " shown " of " total)))
    (if (equal? filter "") "" (string-append " · Filter: " filter "▏"))
    " "))

(define (sessions-empty state filter detail)
  (cond ((equal? state "loading") "Loading sessions…")
        ((equal? state "failed") (string-join (ui-split detail "\n") " "))
        ((equal? filter "") "No saved sessions in this project yet")
        (else (string-append "No session matches " filter))))

(define (sessions-view command state filter shown total detail)
  (string-append (sessions-title state filter shown total)
    "\n Type to filter · ↑↓ select · Enter " (string-join (ui-split command "/") "") " · Esc cancel \n"
    (sessions-empty state filter detail)
    "\n2 1"))

(define (session-age active)
  (define seconds (max 0 (- (string->number (ui-field (ui-snapshot) "time")) (string->number active))))
  (define (ago size unit) (string-append (number->string (quotient seconds size)) unit " ago"))
  (cond ((< seconds 60) "just now")
        ((< seconds 3600) (ago 60 "m"))
        ((< seconds 86400) (ago 3600 "h"))
        (else (ago 86400 "d"))))

(define (fit-column text columns)
  (define size (string-length text))
  (if (> size columns)
      (string-append (substring text 0 (- columns 1)) "…")
      (string-append text (make-string (- columns size) #\space))))

(define (session-message session columns)
  (define text (ui-field session "text"))
  (define damage (ui-field session "damaged"))
  (cond (damage (ui-style "error" (fit-column (string-append "Damaged: " damage) columns)))
        ((equal? text "") (ui-style "muted" (fit-column "No messages" columns)))
        ((ui-field session "selected") (ui-style "bold" (fit-column text columns)))
        (else (fit-column text columns))))

(define (session-card session)
  (define id (string-append "  " (ui-field session "id")))
  (define available (- (string->number (ui-field session "width")) 2 age-column))
  (define beside (- available (string-length id)))
  (define roomy (>= beside shortest-message))
  (define columns (if roomy beside (max shortest-message available)))
  (ui-row (ui-style "accent" (if (ui-field session "selected") "› " "  "))
    (ui-style "muted" (fit-column (session-age (ui-field session "active")) age-column))
    (session-message session columns)
    (ui-style "muted" (if roomy id ""))))

(define session-page-bytes 32000)

(define (read-session-request arguments)
  (define (given path otherwise)
    (define value (json-at arguments path))
    (if (equal? value "null") otherwise value))
  (string-append "{\"id\":" (json-at arguments "/id")
    ",\"limit\":" (number->string session-page-bytes)
    ",\"page\":" (given "/page" "1")
    ",\"tools\":" (given "/tools" "false")
    ",\"turn\":" (json-at arguments "/turn") "}"))

(define (session-speaker entry)
  (define kind (ui-field entry "kind"))
  (define status (ui-field entry "status"))
  (cond ((equal? kind "user") "User")
        ((equal? kind "assistant") "Assistant")
        ((equal? kind "call")
         (string-append "Tool call " (ui-field entry "name") " (" (ui-field entry "call") ")"))
        (else (string-append "Tool result (" (ui-field entry "call") ")"
                (if status (string-append " " status) "")))))

(define (session-entry-text entry)
  (string-append "[Turn " (ui-field entry "turn") "] " (session-speaker entry)
    (if (ui-field entry "continued") " (continued)" "") ":\n" (ui-field entry "text")))

(define (read-session-page raw)
  (define page (ui-json raw))
  (define turn (ui-field page "turn"))
  (define number (ui-field page "page"))
  (define pages (ui-field page "pages"))
  (define entries (ui-field page "entries"))
  (string-append "Session " (ui-field page "id") (if turn (string-append ", turn " turn) "")
    ", page " number " of " pages "\n\n"
    (if (null? entries) "No messages." (string-join (map session-entry-text entries) "\n\n"))
    (if (equal? number pages) ""
        (string-append "\n\nMore follows. Call read_session with the same arguments and page "
          (number->string (+ (string->number number) 1)) "."))))
