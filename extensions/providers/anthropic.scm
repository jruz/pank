(define anthropic-models (provider-models "anthropic"
  '(("claude-opus-5-6" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-sonnet-5-6" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-haiku-5-5" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-fable-5-2" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-fable-5-1" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-opus-5-5" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-sonnet-5-5" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-opus-5" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-sonnet-5" 1000000 "low" "medium" "high" "xhigh" "max")
    ("claude-opus-4-8" 1000000 "low" "medium" "high" "xhigh" "max"))))

(define anthropic-max-tokens 128000)
(define anthropic-cache "{\"type\":\"ephemeral\",\"ttl\":\"1h\"}")
(define anthropic-thinking
  "{\"type\":\"adaptive\",\"block_binding\":{\"prefix_mismatch_behavior\":\"drop_block\"}}")
(define anthropic-completed '("null" "\"end_turn\"" "\"tool_use\"" "\"stop_sequence\""))

(define (anthropic-text content)
  (if (string? content) content
      (apply string-append
        (filter string? (map (lambda (part) (ui-field part "text")) content)))))

(define (anthropic-text-entry role text)
  (define assistant (equal? role "assistant"))
  (define notice (equal? role "developer"))
  (define body (if notice (string-append "<developer-message>\n" text "\n</developer-message>") text))
  (if (equal? text "") #f
      (list (if assistant "assistant" "user")
            (string-append "{\"type\":\"text\",\"text\":" (json-string body) "}"))))

(define (anthropic-tool-use item)
  (string-append "{\"type\":\"tool_use\",\"id\":" (json-string (ui-field item "call_id"))
                 ",\"name\":" (json-string (ui-field item "name"))
                 ",\"input\":" (ui-field item "arguments") "}"))

(define anthropic-result-prefix "{\"type\":\"tool_result\"")
(define (anthropic-tool-result item)
  (string-append anthropic-result-prefix ",\"tool_use_id\":" (json-string (ui-field item "call_id"))
                 ",\"content\":" (json-string (ui-field item "output")) "}"))

(define (anthropic-entry item)
  (define type (ui-field item "type"))
  (define role (ui-field item "role"))
  (cond
    ((equal? type "function_call") (list "assistant" (anthropic-tool-use item)))
    ((equal? type "function_call_output") (list "user" (anthropic-tool-result item)))
    ((and (equal? type "provider_block") (equal? (ui-field item "provider") "anthropic"))
      (list "assistant" (ui-field item "block")))
    (role (anthropic-text-entry role (anthropic-text (ui-field item "content"))))
    (else #f)))

(define (anthropic-group entries groups)
  (cond
    ((null? entries) (reverse groups))
    ((and (pair? groups) (equal? (car (car entries)) (car (car groups))))
      (define merged (cons (car (car groups)) (cons (cadr (car entries)) (cdr (car groups)))))
      (anthropic-group (cdr entries) (cons merged (cdr groups))))
    (else (anthropic-group (cdr entries) (cons (car entries) groups)))))

(define (anthropic-result? block) (ui-prefix block anthropic-result-prefix))
(define (anthropic-results-first blocks)
  (append (filter anthropic-result? blocks)
          (filter (lambda (block) (not (anthropic-result? block))) blocks)))

(define (anthropic-message group)
  (string-append "{\"role\":" (json-string (car group))
                 ",\"content\":" (json-array (anthropic-results-first (reverse (cdr group)))) "}"))

(define (anthropic-messages input)
  (define entries (filter (lambda (entry) entry) (map anthropic-entry (ui-json input))))
  (json-array (map anthropic-message (anthropic-group entries '()))))

(define (anthropic-tool tool)
  (string-append "{\"name\":" (json-at tool "/name")
                 ",\"description\":" (json-at tool "/description")
                 ",\"input_schema\":" (json-at tool "/parameters") "}"))

(define (anthropic-body model effort instructions input tools cache)
  (string-append
    "{\"model\":" model
    ",\"max_tokens\":" (number->string anthropic-max-tokens)
    ",\"stream\":true"
    ",\"thinking\":" anthropic-thinking
    ",\"output_config\":{\"effort\":" effort "}"
    ",\"cache_control\":" anthropic-cache
    ",\"system\":[{\"type\":\"text\",\"text\":" instructions ",\"cache_control\":" anthropic-cache "}]"
    ",\"tools\":" (json-array (map anthropic-tool (json-items tools)))
    ",\"messages\":" (anthropic-messages input) "}"))

(define anthropic-usage "null")
(define anthropic-output-tokens "null")
(define anthropic-items '())
(define anthropic-block "null")
(define anthropic-pieces '())
(define anthropic-signature "\"\"")

(define (anthropic-start-message raw)
  (set! anthropic-usage (json-at raw "/message/usage"))
  (set! anthropic-items '()))

(define (anthropic-start-block raw)
  (set! anthropic-block (json-at raw "/content_block"))
  (set! anthropic-pieces '())
  (set! anthropic-signature "\"\""))

(define (anthropic-add-piece raw path)
  (set! anthropic-pieces (cons (json-text (json-at raw path)) anthropic-pieces)))

(define (anthropic-delta raw)
  (define type (json-text (json-at raw "/delta/type")))
  (cond
    ((equal? type "text_delta") (anthropic-add-piece raw "/delta/text"))
    ((equal? type "input_json_delta") (anthropic-add-piece raw "/delta/partial_json"))
    ((equal? type "thinking_delta") (anthropic-add-piece raw "/delta/thinking"))
    ((equal? type "signature_delta") (set! anthropic-signature (json-at raw "/delta/signature"))))
  type)

(define (anthropic-provider-block block)
  (string-append "{\"type\":\"provider_block\",\"provider\":\"anthropic\",\"block\":" (json-string block) "}"))

(define (anthropic-item block text)
  (define type (json-text (json-at block "/type")))
  (cond
    ((equal? type "text")
      (string-append "{\"role\":\"assistant\",\"content\":" (json-string text) "}"))
    ((equal? type "tool_use")
      (string-append "{\"type\":\"function_call\",\"call_id\":" (json-at block "/id")
                     ",\"name\":" (json-at block "/name")
                     ",\"arguments\":" (json-string (if (equal? text "") "{}" text)) "}"))
    ((equal? type "thinking")
      (anthropic-provider-block
        (string-append "{\"type\":\"thinking\",\"thinking\":" (json-string text)
                       ",\"signature\":" anthropic-signature "}")))
    (else (anthropic-provider-block block))))

(define (anthropic-stop-block)
  (define text (apply string-append (reverse anthropic-pieces)))
  (set! anthropic-items (cons (anthropic-item anthropic-block text) anthropic-items)))

(define (anthropic-finish raw)
  (set! anthropic-output-tokens (json-at raw "/usage/output_tokens"))
  (if (member (json-at raw "/delta/stop_reason") anthropic-completed) "message_delta" "stopped"))

(define (anthropic-track type raw)
  (cond
    ((equal? type "message_start") (anthropic-start-message raw) type)
    ((equal? type "content_block_start") (anthropic-start-block raw) type)
    ((equal? type "content_block_delta") (anthropic-delta raw))
    ((equal? type "content_block_stop") (anthropic-stop-block) type)
    ((equal? type "message_delta") (anthropic-finish raw))
    (else type)))

(define (anthropic-event-kind raw)
  (json-string (anthropic-track (json-text (json-at raw "/type")) raw)))

(define (anthropic-response-event kind)
  (cond
    ((equal? kind "text_delta") "text /delta/text")
    ((equal? kind "message_stop") "complete /type")
    ((equal? kind "error") "error /error/message")
    ((equal? kind "stopped") "failed /delta")
    (else "ignore")))

(define (anthropic-tokens path)
  (define count (json-at anthropic-usage path))
  (if (equal? count "null") 0 (string->number count)))

(define (anthropic-input-tokens)
  (+ (anthropic-tokens "/input_tokens")
     (anthropic-tokens "/cache_read_input_tokens")
     (anthropic-tokens "/cache_creation_input_tokens")))

(define (anthropic-normalized-usage)
  (string-append
    "{\"input_tokens\":" (number->string (anthropic-input-tokens))
    ",\"input_tokens_details\":{\"cached_tokens\":" (json-at anthropic-usage "/cache_read_input_tokens")
    ",\"cache_write_tokens\":" (json-at anthropic-usage "/cache_creation_input_tokens")
    "},\"output_tokens\":" anthropic-output-tokens "}"))

(define (anthropic-complete payload)
  (string-append "{\"output\":" (json-array (reverse anthropic-items))
                 ",\"usage\":" (anthropic-normalized-usage) "}"))

(define (anthropic-fields)
  (list
    (cons 'label "Claude")
    (cons 'models anthropic-models)
    (cons 'authentication '("header" "x-api-key" "ANTHROPIC_API_KEY"))
    (cons 'endpoint "https://api.anthropic.com/v1/messages")
    (cons 'headers '(("anthropic-version" "2026-10-21")
                     ("anthropic-beta" "thinking-binding-controls-2026-08-01")))
    (cons 'session-headers '())
    (cons 'request-body anthropic-body)
    (cons 'event-kind anthropic-event-kind)
    (cons 'response-event anthropic-response-event)
    (cons 'normalize-complete anthropic-complete)
    (cons 'normalize-item normalize-item)
    (cons 'quota-headers '())
    (cons 'quota-paths '())
    (cons 'status-endpoint #f)))

(register-provider-source "anthropic" (lambda () (anthropic-fields)))
