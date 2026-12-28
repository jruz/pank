(define claude-models (provider-models "claude"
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

(define claude-arguments
  '("--output-format" "stream-json" "--verbose" "--input-format" "stream-json"
    "--include-partial-messages" "--tools=" "--allowedTools=mcp__pank" "--permission-mode=dontAsk"
    "--setting-sources=" "--strict-mcp-config" "--disable-slash-commands"
    "--mcp-config={\"mcpServers\":{\"pank\":{\"type\":\"sdk\",\"name\":\"pank\"}}}"))
(define claude-environment
  '(("CLAUDE_AGENT_SDK_CLIENT_APP" "pank") ("ENABLE_TOOL_SEARCH" "false")))
(define claude-hidden '("ANTHROPIC_API_KEY" "ANTHROPIC_AUTH_TOKEN" "CLAUDECODE"))
(define claude-missing "Claude Code is not installed. Install it and make sure the claude command is in PATH")
(define claude-signed-out "Claude Code is signed out. Run claude auth login")
(define claude-result-limit 500000)
(define claude-prefix "mcp__pank__")

(define claude-tools "[]")
(define claude-items '())
(define claude-usage "null")
(define claude-output-tokens "null")
(define claude-error "null")
(define claude-rejected "null")
(define claude-anchor "null")
(define claude-results '())
(define claude-waiting '())

(define (claude-null? value) (equal? value "null"))
(define (claude-present values) (filter (lambda (value) value) values))

(define (claude-control id request)
  (string-append "{\"type\":\"control_request\",\"request_id\":" (json-string id) ",\"request\":" request "}"))

(define (claude-launch instructions tools)
  (set! claude-tools tools)
  (string-append "{\"command\":\"claude\",\"arguments\":" (json-strings claude-arguments)
    ",\"environment\":" (json-array (map json-strings claude-environment))
    ",\"hidden\":" (json-strings claude-hidden)
    ",\"identity\":" (json-string tools)
    ",\"missing\":" (json-string claude-missing)
    ",\"interrupt\":" (json-string (claude-control "interrupt" "{\"subtype\":\"interrupt\"}"))
    ",\"input\":" (json-strings (list (claude-control "initialize"
      (string-append "{\"subtype\":\"initialize\",\"hooks\":null,\"systemPrompt\":[" instructions "],\"systemPromptSnapshot\":false}"))))
    "}"))

(define (claude-select model effort)
  (string-append "{\"arguments\":" (json-strings (list "--model" model "--effort" effort))
    ",\"input\":" (json-strings (list
      (claude-control "model" (string-append "{\"subtype\":\"set_model\",\"model\":" (json-string model) "}"))
      (claude-control "effort"
        (string-append "{\"subtype\":\"apply_flag_settings\",\"settings\":{\"effortLevel\":" (json-string effort) "}}"))))
    "}"))

(define (claude-resume session)
  (json-strings (list "--resume" (json-text (json-at session "/id"))
                      (string-append "--resume-session-at=" (json-text (json-at session "/message"))))))

(define (claude-text content)
  (if (string? content) content
      (apply string-append
        (filter string? (map (lambda (part) (ui-field part "text")) content)))))

(define (claude-note text) (string-append "<developer-message>\n" text "\n</developer-message>"))

(define (claude-prompt? item) (member (ui-field item "role") '("user" "developer")))

(define (claude-spoken item)
  (define text (claude-text (ui-field item "content")))
  (if (equal? (ui-field item "role") "developer") (claude-note text) text))

(define (claude-transcribed item)
  (define type (ui-field item "type"))
  (define role (ui-field item "role"))
  (cond
    ((equal? type "function_call")
      (string-append "Tool call " (ui-field item "name") ": " (ui-field item "arguments")))
    ((equal? type "function_call_output") (string-append "Tool result: " (ui-field item "output")))
    ((equal? role "assistant") (string-append "Assistant: " (claude-text (ui-field item "content"))))
    (role (string-append "User: " (claude-spoken item)))
    (else #f)))

(define (claude-history items)
  (define entries (claude-present (map claude-transcribed items)))
  (if (null? entries) '()
      (list (string-append "<conversation-history>\n" (string-join entries "\n\n") "\n</conversation-history>"))))

(define (claude-split reversed prompts)
  (if (and (pair? reversed) (claude-prompt? (car reversed)))
      (claude-split (cdr reversed) (cons (car reversed) prompts))
      (list (reverse reversed) prompts)))

(define (claude-restored items)
  (define parts (claude-split (reverse items) '()))
  (append (claude-history (car parts)) (map claude-spoken (cadr parts))))

(define (claude-developer item)
  (if (claude-null? item) '()
      (list (claude-note (json-text (json-at item "/content"))))))

(define (claude-message texts)
  (string-append "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":"
    (json-array (map (lambda (text) (string-append "{\"type\":\"text\",\"text\":" (json-string text) "}")) texts))
    "},\"parent_tool_use_id\":null,\"client_composed\":true}"))

(define (claude-remember item)
  (when (equal? (ui-field item "type") "function_call_output")
    (set! claude-results
      (cons (list (ui-field item "call_id") (ui-field item "output")) claude-results))))

(define (claude-begin)
  (set! claude-items '())
  (set! claude-error "null")
  (set! claude-rejected "null")
  (claude-control "usage" "{\"subtype\":\"get_usage\",\"skip_behaviors\":true}"))

(define (claude-answer-waiting)
  (define calls (reverse claude-waiting))
  (set! claude-waiting '())
  (map claude-answer calls))

(define (claude-input mode items note completion)
  (define entries (ui-json items))
  (for-each claude-remember entries)
  (define spoken
    (if (equal? mode "restore") (claude-restored entries)
        (map claude-spoken (filter claude-prompt? entries))))
  (define texts
    (filter (lambda (text) (not (equal? text "")))
      (append (claude-developer note) spoken (claude-developer completion))))
  (json-strings
    (if (null? claude-waiting)
        (list (claude-begin) (claude-message (if (null? texts) '("Continue.") texts)))
        (append (if (null? texts) '() (list (claude-message texts))) (claude-answer-waiting)))))

(define (claude-reply raw response)
  (string-append "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":"
    (json-at raw "/request_id") ",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":"
    (json-at raw "/request/message/id") ",\"result\":" response "}}}}"))

(define (claude-refuse raw)
  (string-append "{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":"
    (json-at raw "/request_id") ",\"error\":\"Pank does not support this request\"}}"))

(define (claude-call-id raw)
  (json-text (json-at raw "/request/message/params/_meta/claudecode~1toolUseId")))

(define (claude-answer raw)
  (define result (assoc (claude-call-id raw) claude-results))
  (claude-reply raw
    (string-append "{\"content\":[{\"type\":\"text\",\"text\":"
      (json-string (if result (cadr result) "Tool cancelled")) "}],\"isError\":" (if result "false" "true") "}")))

(define (claude-tool tool)
  (string-append "{\"name\":" (json-at tool "/name")
    ",\"description\":" (json-at tool "/description")
    ",\"inputSchema\":" (json-at tool "/parameters")
    ",\"_meta\":{\"anthropic/maxResultSizeChars\":" (number->string claude-result-limit) "}}"))

(define claude-server
  "{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"pank\",\"version\":\"1\"}}")

(define (claude-send line) (string-append "{\"type\":\"reply\",\"input\":" (json-strings (list line)) "}"))

(define claude-ignored "{\"type\":\"ignore\"}")

(define (claude-called? id)
  (member (json-string id) (map (lambda (item) (json-at item "/call_id")) claude-items)))

(define (claude-call raw)
  (define id (claude-call-id raw))
  (cond
    ((and (not (assoc id claude-results)) (claude-called? id))
      (set! claude-waiting (cons raw claude-waiting))
      (string-append "{\"type\":\"calls\"," (claude-round) "}"))
    (else (claude-send (claude-answer raw)))))

(define (claude-request raw)
  (define method (json-at raw "/request/message/method"))
  (cond
    ((not (equal? (json-at raw "/request/subtype") "\"mcp_message\"")) (claude-send (claude-refuse raw)))
    ((equal? method "\"initialize\"") (claude-send (claude-reply raw claude-server)))
    ((equal? method "\"tools/list\"")
      (claude-send (claude-reply raw
        (string-append "{\"tools\":" (json-array (map claude-tool (json-items claude-tools))) "}"))))
    ((equal? method "\"tools/call\"") (claude-call raw))
    (else (claude-send (claude-reply raw "{}")))))

(define (claude-tokens path)
  (define count (json-at claude-usage path))
  (if (claude-null? count) 0 (string->number count)))

(define (claude-normalized-usage)
  (if (claude-null? claude-usage) "null"
      (string-append
        "{\"input_tokens\":" (number->string (+ (claude-tokens "/input_tokens")
                                                (claude-tokens "/cache_read_input_tokens")
                                                (claude-tokens "/cache_creation_input_tokens")))
        ",\"input_tokens_details\":{\"cached_tokens\":" (json-at claude-usage "/cache_read_input_tokens")
        ",\"cache_write_tokens\":" (json-at claude-usage "/cache_creation_input_tokens")
        "},\"output_tokens\":" claude-output-tokens "}")))

(define (claude-round)
  (define items (reverse claude-items))
  (define usage (claude-normalized-usage))
  (set! claude-items '())
  (set! claude-usage "null")
  (set! claude-output-tokens "null")
  (string-append "\"output\":" (json-array items) ",\"usage\":" usage))

(define (claude-tool-name name)
  (if (ui-prefix name claude-prefix)
      (substring name (string-length claude-prefix) (string-length name))
      name))

(define (claude-item block)
  (define type (json-at block "/type"))
  (cond
    ((equal? type "\"text\"") (string-append "{\"role\":\"assistant\",\"content\":" (json-at block "/text") "}"))
    ((equal? type "\"tool_use\"")
      (string-append "{\"type\":\"function_call\",\"call_id\":" (json-at block "/id")
        ",\"name\":" (json-string (claude-tool-name (json-text (json-at block "/name"))))
        ",\"arguments\":" (json-string (json-at block "/input")) "}"))
    (else #f)))

(define (claude-assistant raw)
  (define failure (json-at raw "/error"))
  (cond
    ((claude-null? failure)
      (define items (claude-present (map claude-item (json-items (json-at raw "/message/content")))))
      (set! claude-anchor (json-at raw "/uuid"))
      (set! claude-items (append (reverse items) claude-items)))
    (else (set! claude-error failure)))
  claude-ignored)

(define (claude-settled-calls raw)
  (define content (json-at raw "/message/content"))
  (if (ui-prefix content "[")
      (map (lambda (block) (json-at block "/tool_use_id")) (json-items content))
      '()))

(define (claude-echo raw)
  (define settled (claude-settled-calls raw))
  (set! claude-items
    (filter (lambda (item)
              (define id (json-at item "/call_id"))
              (or (claude-null? id) (not (member id settled))))
            claude-items))
  claude-ignored)

(define (claude-stream raw)
  (define type (json-at raw "/event/type"))
  (cond
    ((equal? type "\"message_start\"")
      (set! claude-usage (json-at raw "/event/message/usage"))
      (set! claude-output-tokens (json-at claude-usage "/output_tokens"))
      claude-ignored)
    ((equal? type "\"message_delta\"")
      (define total (json-at raw "/event/usage/output_tokens"))
      (unless (claude-null? total) (set! claude-output-tokens total))
      claude-ignored)
    ((or (equal? (json-at raw "/event/content_block/type") "\"thinking\"")
         (equal? (json-at raw "/event/delta/type") "\"thinking_delta\""))
      "{\"type\":\"reasoning\",\"active\":true}")
    ((equal? type "\"content_block_stop\"") "{\"type\":\"reasoning\",\"active\":false}")
    ((equal? type "\"content_block_start\"") "{\"type\":\"message\"}")
    ((equal? (json-at raw "/event/delta/type") "\"text_delta\"")
      (string-append "{\"type\":\"text\",\"delta\":" (json-at raw "/event/delta/text") "}"))
    (else claude-ignored)))

(define (claude-failed message settled limit)
  (string-append "{\"type\":\"failed\",\"message\":" (json-string message) ",\"settled\":" settled
    ",\"limit\":" limit "}"))

(define (claude-rate-limit raw)
  (define info (json-at raw "/rate_limit_info"))
  (set! claude-rejected (if (equal? (json-at info "/status") "\"rejected\"") info "null"))
  claude-ignored)

(define (claude-limit)
  (define needs-credits (equal? (json-at claude-rejected "/errorCode") "\"credits_required\""))
  (cond
    ((claude-null? claude-rejected) "null")
    ((not (equal? claude-error "\"rate_limit\"")) "null")
    (else
      (string-append "{\"resets_at\":"
        (if needs-credits "null" (json-at claude-rejected "/resetsAt")) "}"))))

(define (claude-reason raw)
  (define result (json-at raw "/result"))
  (define reported (if (claude-null? result) (json-at raw "/errors/0") result))
  (cond
    ((or (equal? claude-error "\"authentication_failed\"") (equal? (json-at raw "/api_error") "\"no_credential\""))
      claude-signed-out)
    ((claude-null? reported) "Claude Code reported no reason")
    (else (json-text reported))))

(define (claude-result raw)
  (cond
    ((equal? (json-at raw "/is_error") "true") (claude-failed (claude-reason raw) "true" (claude-limit)))
    ((not (member (json-at raw "/queued_turn_count") '("null" "0"))) claude-ignored)
    (else
      (string-append "{\"type\":\"finished\"," (claude-round)
        ",\"session\":{\"id\":" (json-at raw "/session_id") ",\"message\":" claude-anchor "}}"))))

(define (claude-days year month day)
  (define shifted (if (> month 2) year (- year 1)))
  (define era (quotient shifted 400))
  (define cycle (- shifted (* era 400)))
  (define elapsed (+ (quotient (+ (* 153 (modulo (+ month 9) 12)) 2) 5) (- day 1)))
  (+ (* era 146097) (* cycle 365) (quotient cycle 4) (- (quotient cycle 100)) elapsed -719468))

(define (claude-timestamp text)
  (define (part start end) (string->number (substring text start end)))
  (number->string
    (+ (* 86400 (claude-days (part 0 4) (part 5 7) (part 8 10)))
       (* 3600 (part 11 13)) (* 60 (part 14 16)) (part 17 19))))

(define (claude-window limits path minutes)
  (define used (json-at limits (string-append path "/utilization")))
  (define reset (json-at limits (string-append path "/resets_at")))
  (if (claude-null? used) #f
      (string-append "{\"window_minutes\":" minutes ",\"used_percent\":" used
        ",\"reset_at\":" (if (claude-null? reset) "null" (claude-timestamp (json-text reset))) "}")))

(define (claude-limits raw)
  (define limits (json-at raw "/response/response/rate_limits"))
  (string-append "{\"type\":\"limits\",\"windows\":"
    (json-array (claude-present
      (list (claude-window limits "/five_hour" "300") (claude-window limits "/seven_day" "10080")))) "}"))

(define (claude-response raw)
  (define id (json-at raw "/response/request_id"))
  (define failed (equal? (json-at raw "/response/subtype") "\"error\""))
  (cond
    ((and failed (member id '("\"usage\"" "\"interrupt\""))) claude-ignored)
    (failed (claude-failed (json-text (json-at raw "/response/error")) "false" "null"))
    ((equal? id "\"initialize\"") "{\"type\":\"ready\"}")
    ((equal? id "\"usage\"") (claude-limits raw))
    (else claude-ignored)))

(define (claude-event raw)
  (define type (json-text (json-at raw "/type")))
  (cond
    ((equal? type "stream_event") (claude-stream raw))
    ((equal? type "assistant") (claude-assistant raw))
    ((equal? type "user") (claude-echo raw))
    ((equal? type "control_request") (claude-request raw))
    ((equal? type "control_response") (claude-response raw))
    ((equal? type "rate_limit_event") (claude-rate-limit raw))
    ((equal? type "result") (claude-result raw))
    ((and (equal? type "system") (equal? (json-at raw "/subtype") "\"status\"")) "{\"type\":\"started\"}")
    (else claude-ignored)))

(define (claude-quota-slot minutes)
  (cond ((equal? minutes "300") "short")
        ((equal? minutes "10080") "long")
        (else "ignore")))

(define (claude-fields)
  (list
    (cons 'label "Claude")
    (cons 'models claude-models)
    (cons 'cache-seconds 3600)
    (cons 'process-launch claude-launch)
    (cons 'process-select claude-select)
    (cons 'process-resume claude-resume)
    (cons 'process-input claude-input)
    (cons 'process-event claude-event)
    (cons 'quota-slot claude-quota-slot)
    (cons 'status-endpoint #f)))

(register-provider-source "claude" (lambda () (claude-fields)))
