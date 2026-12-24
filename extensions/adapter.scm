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

(define (transport backend)
  (cond ((equal? backend "codex") "session-refresh")
        ((equal? backend "openai") "stateless")
        (else #f)))

(define (response-event type)
  (cond
    ((equal? type "response.output_text.delta") "text /delta")
    ((equal? type "response.completed") "complete /response")
    ((equal? type "codex.rate_limits") "limits /rate_limits")
    ((equal? type "error") "error /message")
    ((or (equal? type "response.failed") (equal? type "response.incomplete")) "failed /response")
    (else "ignore")))

(define (event-kind raw) (json-at raw "/type"))
(define (normalize-complete payload)
  (string-append "{\"output\":" (json-at payload "/output")
                 ",\"usage\":" (json-at payload "/usage") "}"))
(define (normalize-limits payload) payload)
(define (normalize-item item) item)
(define (invocation item)
  (if (equal? (json-at item "/type") "\"function_call\"") item "null"))
(define (tool-output id result)
  (string-append "{\"type\":\"function_call_output\",\"call_id\":" id ",\"output\":" result "}"))
(define (quota-headers)
  "[[\"x-codex-primary-window-minutes\",\"x-codex-primary-used-percent\",\"x-codex-primary-reset-at\"],[\"x-codex-secondary-window-minutes\",\"x-codex-secondary-used-percent\",\"x-codex-secondary-reset-at\"]]")
(define (quota-paths) "[\"/primary\",\"/secondary\"]")
(define (quota-slot minutes)
  (cond ((equal? minutes "300") "short")
        ((equal? minutes "10080") "long")
        (else "ignore")))

(define (status-source backend)
  (if (equal? backend "codex")
      (json-string "https://chatgpt.com/backend-api/wham/usage")
      "null"))

(define (status-windows raw)
  (define (window path)
    (define data (json-at raw path))
    (if (equal? data "null") #f
        (string-append "{\"window_minutes\":"
          (number->string (quotient (string->number (json-at data "/limit_window_seconds")) 60))
          ",\"used_percent\":" (json-at data "/used_percent")
          ",\"reset_at\":" (json-at data "/reset_at") "}")))
  (define windows (filter (lambda (item) item)
    (list (window "/rate_limit/primary_window") (window "/rate_limit/secondary_window"))))
  (string-append "[" (string-join windows ",") "]"))

(define (session-call call)
  (if (equal? call "null") "null"
      (string-append "{\"type\":\"tool_call\",\"callId\":" (json-at call "/call_id")
                     ",\"parentCallId\":" (json-at call "/parentCallId")
                     ",\"name\":" (json-at call "/name")
                     ",\"arguments\":" (json-text (json-at call "/arguments")) "}")))

(define (session-result id output elapsed status details)
  (string-append "{\"type\":\"tool_result\",\"callId\":" id ",\"content\":" output
                 ",\"durationMs\":" elapsed ",\"status\":" status ",\"details\":" details "}"))

(define (session-replay entry)
  (tool-output (json-at entry "/callId") (json-at entry "/content")))

(define (session-entry item)
  (if (equal? (json-at item "/type") "\"function_call_output\"")
      (session-result (json-at item "/call_id") (json-at item "/output") "null" (json-string "success") "null")
      (session-call (invocation item))))
