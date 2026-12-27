(define (portable? item)
  (not (equal? (json-at item "/type") "\"provider_block\"")))
(define (portable-input input)
  (json-array (filter portable? (json-items input))))

(define (request-body model effort instructions input tools cache)
  (define fields (request-fields))
  (string-append
    "{\"model\":" model
    ",\"instructions\":" instructions
    ",\"input\":" (portable-input input)
    ",\"tools\":" tools
    ",\"store\":false,\"stream\":true"
    ",\"reasoning\":{\"effort\":" effort (if fields (car fields) "") "}" (if fields (cadr fields) "")
    (if (equal? cache "null") "" (string-append ",\"prompt_cache_key\":" cache))
    "}"))

(define (response-event type)
  (cond
    ((member type '("reasoning.start" "response.reasoning_text.delta" "response.reasoning_summary_text.delta")) "reasoning")
    ((member type '("response.output_item.done" "response.reasoning_text.done" "response.reasoning_summary_text.done")) "settled")
    ((equal? type "response.output_text.delta") "text /delta")
    ((equal? type "response.output_item.added") "message")
    ((equal? type "response.completed") "complete /response")
    ((equal? type "error") "error /message")
    ((equal? type "error.nested") "error /error/message")
    ((or (equal? type "response.failed") (equal? type "response.incomplete")) "failed /response")
    (else "ignore")))

(define (json-document raw)
  (with-handler (lambda (failure) "null")
    (car (json-items (string-append "[" raw "]")))))

(define (rejection-text document path)
  (with-handler (lambda (failure) "")
    (trim (json-text (json-at document path)))))

(define (rejected message)
  (string-append "{\"message\":" (json-string message) ",\"limit\":null}"))

(define (usage-limited message resets-at)
  (string-append "{\"message\":" (json-string message)
    ",\"limit\":{\"resets_at\":" (if resets-at (number->string resets-at) "null") "}}"))

(define (rejection status body now)
  (define document (json-document body))
  (define texts
    (filter (lambda (text) (not (equal? text "")))
      (map (lambda (path) (rejection-text document path)) '("/error/message" "/detail"))))
  (rejected (string-append "HTTP " status (if (null? texts) "" (string-append ": " (car texts))))))

(define (provider-rejection name status body now)
  (define field (assoc 'rejection (provider-fields name)))
  ((if field (cdr field) rejection) status body now))

(define (event-kind raw)
  (define type (json-at raw "/type"))
  (cond
    ((and (equal? type "\"response.output_item.added\"")
          (equal? (json-at raw "/item/type") "\"reasoning\"")) "\"reasoning.start\"")
    ((and (member type '("null" "\"error\""))
          (equal? (json-at raw "/message") "null")
          (not (equal? (json-at raw "/error/message") "null"))) "\"error.nested\"")
    (else type)))
(define (normalize-complete payload)
  (string-append "{\"output\":" (json-at payload "/output")
                 ",\"usage\":" (json-at payload "/usage") "}"))
(define (normalize-item item) item)
(define (invocation item)
  (if (equal? (json-at item "/type") "\"function_call\"") item "null"))
(define (tool-output id result)
  (string-append "{\"type\":\"function_call_output\",\"call_id\":" id ",\"output\":" result "}"))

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
