(define (request-body model effort instructions input tools cache)
  (string-append
    "{\"model\":" model
    ",\"instructions\":" instructions
    ",\"input\":" input
    ",\"tools\":" tools
    ",\"store\":false,\"stream\":true"
    ",\"reasoning\":{\"effort\":" effort "}"
    (if (equal? cache "null") "" (string-append ",\"prompt_cache_key\":" cache))
    "}"))

(define (response-event type)
  (cond
    ((equal? type "response.output_text.delta") "text /delta")
    ((equal? type "response.completed") "complete /response")
    ((equal? type "codex.rate_limits") "limits /rate_limits")
    ((equal? type "error") "error /message")
    ((or (equal? type "response.failed") (equal? type "response.incomplete")) "failed /response")
    (else "ignore")))
