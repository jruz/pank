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
