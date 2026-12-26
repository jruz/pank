(define turn-details 34)
(define shortest-preview 12)

(define (compact-count count)
  (if (< count 1000) (number->string count)
      (string-append (number->string (quotient count 1000)) "k")))

(define (context-remaining facts)
  (define input (ui-field (ui-field facts "usage") "input"))
  (define window (or (ui-field (ui-field facts "model") "context") ""))
  (define budget (handoff-budget window))
  (if input
      (string-append (compact-count (max 0 (- budget (string->number input)))) " of "
        (compact-count budget) " tokens left after the last request")
      (string-append (compact-count budget) " token budget")))

(define (context-view active total notice)
  (string-append " Context: " active " of " total " turns active · " (context-remaining (ui-snapshot)) " \n"
    (if (equal? notice "") " ↑↓ select · Space omit or restore · Esc close · ? help "
        (string-append " " (string-join (ui-split notice "\n") " ") " "))
    "\nNo completed turns yet\n2 1"))

(define (turn-preview text columns)
  (cond ((<= (string-length text) columns) text)
        (else (string-append (substring text 0 (- columns 1)) "…"))))

(define (turn-state included pending)
  (cond (pending (ui-style "warning" (if included "  omitting next" "  restoring next")))
        (included "")
        (else (ui-style "muted" "  omitted"))))

(define (turn-size bytes)
  (define tokens (quotient (string->number bytes) bytes-per-token))
  (string-append "  ~" (compact-count tokens) " tokens"))

(define (context-card turn)
  (define included (ui-field turn "included"))
  (define selected (ui-field turn "selected"))
  (define columns (max shortest-preview (- (string->number (ui-field turn "width")) turn-details)))
  (define text (turn-preview (ui-field turn "text") columns))
  (ui-row (ui-style "accent" (if selected "› " "  "))
    (if included (ui-style "string" "✓ ") (ui-style "muted" "○ "))
    (ui-style "muted" (string-append (ui-field turn "number") "  "))
    (cond (selected (ui-style "bold" text)) (included text) (else (ui-style "muted" text)))
    (ui-style "muted" (turn-size (ui-field turn "bytes")))
    (turn-state included (ui-field turn "pending"))))
