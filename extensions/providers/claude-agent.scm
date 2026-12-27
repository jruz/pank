(define claude-agent-models (provider-models "claude-agent"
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

(define claude-agent-arguments
  '("--output-format" "stream-json" "--verbose" "--input-format" "stream-json"
    "--include-partial-messages" "--tools=" "--allowedTools=mcp__pank" "--permission-mode=dontAsk"
    "--setting-sources=" "--strict-mcp-config" "--disable-slash-commands"
    "--mcp-config={\"mcpServers\":{\"pank\":{\"type\":\"sdk\",\"name\":\"pank\"}}}"))
(define claude-agent-environment
  '(("CLAUDE_AGENT_SDK_CLIENT_APP" "pank") ("ENABLE_TOOL_SEARCH" "false")))
(define claude-agent-hidden '("ANTHROPIC_API_KEY" "ANTHROPIC_AUTH_TOKEN" "CLAUDECODE"))
(define claude-agent-missing "Claude Code is not installed. Install it and make sure the claude command is in PATH")
(define claude-agent-signed-out "Claude Code is signed out. Run claude auth login")
(define claude-agent-result-limit 500000)
(define claude-agent-prefix "mcp__pank__")

(define claude-agent-tools "[]")
(define claude-agent-items '())
(define claude-agent-usage "null")
(define claude-agent-output-tokens "null")
(define claude-agent-error "null")
(define claude-agent-rejected "null")
(define claude-agent-anchor "null")
(define claude-agent-results '())
(define claude-agent-waiting '())

(define (claude-agent-null? value) (equal? value "null"))
(define (claude-agent-present values) (filter (lambda (value) value) values))

(define (claude-agent-control id request)
  (string-append "{\"type\":\"control_request\",\"request_id\":" (json-string id) ",\"request\":" request "}"))

(define (claude-agent-launch instructions tools)
  (set! claude-agent-tools tools)
  (string-append "{\"command\":\"claude\",\"arguments\":" (json-strings claude-agent-arguments)
    ",\"environment\":" (json-array (map json-strings claude-agent-environment))
    ",\"hidden\":" (json-strings claude-agent-hidden)
    ",\"identity\":" (json-string tools)
    ",\"missing\":" (json-string claude-agent-missing)
    ",\"interrupt\":" (json-string (claude-agent-control "interrupt" "{\"subtype\":\"interrupt\"}"))
    ",\"input\":" (json-strings (list (claude-agent-control "initialize"
      (string-append "{\"subtype\":\"initialize\",\"hooks\":null,\"systemPrompt\":[" instructions "],\"systemPromptSnapshot\":false}"))))
    "}"))

(define (claude-agent-select model effort)
  (string-append "{\"arguments\":" (json-strings (list "--model" model "--effort" effort))
    ",\"input\":" (json-strings (list
      (claude-agent-control "model" (string-append "{\"subtype\":\"set_model\",\"model\":" (json-string model) "}"))
      (claude-agent-control "effort"
        (string-append "{\"subtype\":\"apply_flag_settings\",\"settings\":{\"effortLevel\":" (json-string effort) "}}"))))
    "}"))

(define (claude-agent-resume session)
  (json-strings (list "--resume" (json-text (json-at session "/id"))
                      (string-append "--resume-session-at=" (json-text (json-at session "/message"))))))

(define (claude-agent-text content)
  (if (string? content) content
      (apply string-append
        (filter string? (map (lambda (part) (ui-field part "text")) content)))))

(define (claude-agent-note text) (string-append "<developer-message>\n" text "\n</developer-message>"))

(define (claude-agent-prompt? item) (member (ui-field item "role") '("user" "developer")))

(define (claude-agent-spoken item)
  (define text (claude-agent-text (ui-field item "content")))
  (if (equal? (ui-field item "role") "developer") (claude-agent-note text) text))

(define (claude-agent-transcribed item)
  (define type (ui-field item "type"))
  (define role (ui-field item "role"))
  (cond
    ((equal? type "function_call")
      (string-append "Tool call " (ui-field item "name") ": " (ui-field item "arguments")))
    ((equal? type "function_call_output") (string-append "Tool result: " (ui-field item "output")))
    ((equal? role "assistant") (string-append "Assistant: " (claude-agent-text (ui-field item "content"))))
    (role (string-append "User: " (claude-agent-spoken item)))
    (else #f)))

(define (claude-agent-history items)
  (define entries (claude-agent-present (map claude-agent-transcribed items)))
  (if (null? entries) '()
      (list (string-append "<conversation-history>\n" (string-join entries "\n\n") "\n</conversation-history>"))))

(define (claude-agent-split reversed prompts)
  (if (and (pair? reversed) (claude-agent-prompt? (car reversed)))
      (claude-agent-split (cdr reversed) (cons (car reversed) prompts))
      (list (reverse reversed) prompts)))

(define (claude-agent-restored items)
  (define parts (claude-agent-split (reverse items) '()))
  (append (claude-agent-history (car parts)) (map claude-agent-spoken (cadr parts))))

(define (claude-agent-developer item)
  (if (claude-agent-null? item) '()
      (list (claude-agent-note (json-text (json-at item "/content"))))))

(define (claude-agent-message texts)
  (string-append "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":"
    (json-array (map (lambda (text) (string-append "{\"type\":\"text\",\"text\":" (json-string text) "}")) texts))
    "},\"parent_tool_use_id\":null,\"client_composed\":true}"))

(define (claude-agent-remember item)
  (when (equal? (ui-field item "type") "function_call_output")
    (set! claude-agent-results
      (cons (list (ui-field item "call_id") (ui-field item "output")) claude-agent-results))))

(define (claude-agent-begin)
  (set! claude-agent-items '())
  (set! claude-agent-error "null")
  (set! claude-agent-rejected "null")
  (claude-agent-control "usage" "{\"subtype\":\"get_usage\",\"skip_behaviors\":true}"))

(define (claude-agent-answer-waiting)
  (define calls (reverse claude-agent-waiting))
  (set! claude-agent-waiting '())
  (map claude-agent-answer calls))

(define (claude-agent-input mode items note completion)
  (define entries (ui-json items))
  (for-each claude-agent-remember entries)
  (define spoken
    (if (equal? mode "restore") (claude-agent-restored entries)
        (map claude-agent-spoken (filter claude-agent-prompt? entries))))
  (define texts
    (filter (lambda (text) (not (equal? text "")))
      (append (claude-agent-developer note) spoken (claude-agent-developer completion))))
  (json-strings
    (if (null? claude-agent-waiting)
        (list (claude-agent-begin) (claude-agent-message (if (null? texts) '("Continue.") texts)))
        (append (if (null? texts) '() (list (claude-agent-message texts))) (claude-agent-answer-waiting)))))

(define (claude-agent-reply raw response)
  (string-append "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":"
    (json-at raw "/request_id") ",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":"
    (json-at raw "/request/message/id") ",\"result\":" response "}}}}"))

(define (claude-agent-refuse raw)
  (string-append "{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":"
    (json-at raw "/request_id") ",\"error\":\"Pank does not support this request\"}}"))

(define (claude-agent-call-id raw)
  (json-text (json-at raw "/request/message/params/_meta/claudecode~1toolUseId")))

(define (claude-agent-answer raw)
  (define result (assoc (claude-agent-call-id raw) claude-agent-results))
  (claude-agent-reply raw
    (string-append "{\"content\":[{\"type\":\"text\",\"text\":"
      (json-string (if result (cadr result) "Tool cancelled")) "}],\"isError\":" (if result "false" "true") "}")))

(define (claude-agent-tool tool)
  (string-append "{\"name\":" (json-at tool "/name")
    ",\"description\":" (json-at tool "/description")
    ",\"inputSchema\":" (json-at tool "/parameters")
    ",\"_meta\":{\"anthropic/maxResultSizeChars\":" (number->string claude-agent-result-limit) "}}"))

(define claude-agent-server
  "{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"pank\",\"version\":\"1\"}}")

(define (claude-agent-send line) (string-append "{\"type\":\"reply\",\"input\":" (json-strings (list line)) "}"))

(define claude-agent-ignored "{\"type\":\"ignore\"}")

(define (claude-agent-called? id)
  (member (json-string id) (map (lambda (item) (json-at item "/call_id")) claude-agent-items)))

(define (claude-agent-call raw)
  (define id (claude-agent-call-id raw))
  (cond
    ((and (not (assoc id claude-agent-results)) (claude-agent-called? id))
      (set! claude-agent-waiting (cons raw claude-agent-waiting))
      (string-append "{\"type\":\"calls\"," (claude-agent-round) "}"))
    (else (claude-agent-send (claude-agent-answer raw)))))

(define (claude-agent-request raw)
  (define method (json-at raw "/request/message/method"))
  (cond
    ((not (equal? (json-at raw "/request/subtype") "\"mcp_message\"")) (claude-agent-send (claude-agent-refuse raw)))
    ((equal? method "\"initialize\"") (claude-agent-send (claude-agent-reply raw claude-agent-server)))
    ((equal? method "\"tools/list\"")
      (claude-agent-send (claude-agent-reply raw
        (string-append "{\"tools\":" (json-array (map claude-agent-tool (json-items claude-agent-tools))) "}"))))
    ((equal? method "\"tools/call\"") (claude-agent-call raw))
    (else (claude-agent-send (claude-agent-reply raw "{}")))))

(define (claude-agent-tokens path)
  (define count (json-at claude-agent-usage path))
  (if (claude-agent-null? count) 0 (string->number count)))

(define (claude-agent-normalized-usage)
  (if (claude-agent-null? claude-agent-usage) "null"
      (string-append
        "{\"input_tokens\":" (number->string (+ (claude-agent-tokens "/input_tokens")
                                                (claude-agent-tokens "/cache_read_input_tokens")
                                                (claude-agent-tokens "/cache_creation_input_tokens")))
        ",\"input_tokens_details\":{\"cached_tokens\":" (json-at claude-agent-usage "/cache_read_input_tokens")
        ",\"cache_write_tokens\":" (json-at claude-agent-usage "/cache_creation_input_tokens")
        "},\"output_tokens\":" claude-agent-output-tokens "}")))

(define (claude-agent-round)
  (define items (reverse claude-agent-items))
  (define usage (claude-agent-normalized-usage))
  (set! claude-agent-items '())
  (set! claude-agent-usage "null")
  (set! claude-agent-output-tokens "null")
  (string-append "\"output\":" (json-array items) ",\"usage\":" usage))

(define (claude-agent-tool-name name)
  (if (ui-prefix name claude-agent-prefix)
      (substring name (string-length claude-agent-prefix) (string-length name))
      name))

(define (claude-agent-item block)
  (define type (json-at block "/type"))
  (cond
    ((equal? type "\"text\"") (string-append "{\"role\":\"assistant\",\"content\":" (json-at block "/text") "}"))
    ((equal? type "\"tool_use\"")
      (string-append "{\"type\":\"function_call\",\"call_id\":" (json-at block "/id")
        ",\"name\":" (json-string (claude-agent-tool-name (json-text (json-at block "/name"))))
        ",\"arguments\":" (json-string (json-at block "/input")) "}"))
    (else #f)))

(define (claude-agent-assistant raw)
  (define failure (json-at raw "/error"))
  (cond
    ((claude-agent-null? failure)
      (define items (claude-agent-present (map claude-agent-item (json-items (json-at raw "/message/content")))))
      (set! claude-agent-anchor (json-at raw "/uuid"))
      (set! claude-agent-items (append (reverse items) claude-agent-items)))
    (else (set! claude-agent-error failure)))
  claude-agent-ignored)

(define (claude-agent-settled-calls raw)
  (define content (json-at raw "/message/content"))
  (if (ui-prefix content "[")
      (map (lambda (block) (json-at block "/tool_use_id")) (json-items content))
      '()))

(define (claude-agent-echo raw)
  (define settled (claude-agent-settled-calls raw))
  (set! claude-agent-items
    (filter (lambda (item)
              (define id (json-at item "/call_id"))
              (or (claude-agent-null? id) (not (member id settled))))
            claude-agent-items))
  claude-agent-ignored)

(define (claude-agent-stream raw)
  (define type (json-at raw "/event/type"))
  (cond
    ((equal? type "\"message_start\"")
      (set! claude-agent-usage (json-at raw "/event/message/usage"))
      (set! claude-agent-output-tokens (json-at claude-agent-usage "/output_tokens"))
      claude-agent-ignored)
    ((equal? type "\"message_delta\"")
      (define total (json-at raw "/event/usage/output_tokens"))
      (unless (claude-agent-null? total) (set! claude-agent-output-tokens total))
      claude-agent-ignored)
    ((or (equal? (json-at raw "/event/content_block/type") "\"thinking\"")
         (equal? (json-at raw "/event/delta/type") "\"thinking_delta\""))
      "{\"type\":\"reasoning\",\"active\":true}")
    ((equal? type "\"content_block_stop\"") "{\"type\":\"reasoning\",\"active\":false}")
    ((equal? type "\"content_block_start\"") "{\"type\":\"message\"}")
    ((equal? (json-at raw "/event/delta/type") "\"text_delta\"")
      (string-append "{\"type\":\"text\",\"delta\":" (json-at raw "/event/delta/text") "}"))
    (else claude-agent-ignored)))

(define (claude-agent-failed message settled limit)
  (string-append "{\"type\":\"failed\",\"message\":" (json-string message) ",\"settled\":" settled
    ",\"limit\":" limit "}"))

(define (claude-agent-rate-limit raw)
  (define info (json-at raw "/rate_limit_info"))
  (set! claude-agent-rejected (if (equal? (json-at info "/status") "\"rejected\"") info "null"))
  claude-agent-ignored)

(define (claude-agent-limit)
  (define needs-credits (equal? (json-at claude-agent-rejected "/errorCode") "\"credits_required\""))
  (cond
    ((claude-agent-null? claude-agent-rejected) "null")
    ((not (equal? claude-agent-error "\"rate_limit\"")) "null")
    (else
      (string-append "{\"resets_at\":"
        (if needs-credits "null" (json-at claude-agent-rejected "/resetsAt")) "}"))))

(define (claude-agent-reason raw)
  (define result (json-at raw "/result"))
  (define reported (if (claude-agent-null? result) (json-at raw "/errors/0") result))
  (cond
    ((or (equal? claude-agent-error "\"authentication_failed\"") (equal? (json-at raw "/api_error") "\"no_credential\""))
      claude-agent-signed-out)
    ((claude-agent-null? reported) "Claude Code reported no reason")
    (else (json-text reported))))

(define (claude-agent-result raw)
  (cond
    ((equal? (json-at raw "/is_error") "true") (claude-agent-failed (claude-agent-reason raw) "true" (claude-agent-limit)))
    ((not (member (json-at raw "/queued_turn_count") '("null" "0"))) claude-agent-ignored)
    (else
      (string-append "{\"type\":\"finished\"," (claude-agent-round)
        ",\"session\":{\"id\":" (json-at raw "/session_id") ",\"message\":" claude-agent-anchor "}}"))))

(define (claude-agent-days year month day)
  (define shifted (if (> month 2) year (- year 1)))
  (define era (quotient shifted 400))
  (define cycle (- shifted (* era 400)))
  (define elapsed (+ (quotient (+ (* 153 (modulo (+ month 9) 12)) 2) 5) (- day 1)))
  (+ (* era 146097) (* cycle 365) (quotient cycle 4) (- (quotient cycle 100)) elapsed -719468))

(define (claude-agent-timestamp text)
  (define (part start end) (string->number (substring text start end)))
  (number->string
    (+ (* 86400 (claude-agent-days (part 0 4) (part 5 7) (part 8 10)))
       (* 3600 (part 11 13)) (* 60 (part 14 16)) (part 17 19))))

(define (claude-agent-window limits path minutes)
  (define used (json-at limits (string-append path "/utilization")))
  (define reset (json-at limits (string-append path "/resets_at")))
  (if (claude-agent-null? used) #f
      (string-append "{\"window_minutes\":" minutes ",\"used_percent\":" used
        ",\"reset_at\":" (if (claude-agent-null? reset) "null" (claude-agent-timestamp (json-text reset))) "}")))

(define (claude-agent-limits raw)
  (define limits (json-at raw "/response/response/rate_limits"))
  (string-append "{\"type\":\"limits\",\"windows\":"
    (json-array (claude-agent-present
      (list (claude-agent-window limits "/five_hour" "300") (claude-agent-window limits "/seven_day" "10080")))) "}"))

(define (claude-agent-response raw)
  (define id (json-at raw "/response/request_id"))
  (define failed (equal? (json-at raw "/response/subtype") "\"error\""))
  (cond
    ((and failed (member id '("\"usage\"" "\"interrupt\""))) claude-agent-ignored)
    (failed (claude-agent-failed (json-text (json-at raw "/response/error")) "false" "null"))
    ((equal? id "\"initialize\"") "{\"type\":\"ready\"}")
    ((equal? id "\"usage\"") (claude-agent-limits raw))
    (else claude-agent-ignored)))

(define (claude-agent-event raw)
  (define type (json-text (json-at raw "/type")))
  (cond
    ((equal? type "stream_event") (claude-agent-stream raw))
    ((equal? type "assistant") (claude-agent-assistant raw))
    ((equal? type "user") (claude-agent-echo raw))
    ((equal? type "control_request") (claude-agent-request raw))
    ((equal? type "control_response") (claude-agent-response raw))
    ((equal? type "rate_limit_event") (claude-agent-rate-limit raw))
    ((equal? type "result") (claude-agent-result raw))
    ((and (equal? type "system") (equal? (json-at raw "/subtype") "\"status\"")) "{\"type\":\"started\"}")
    (else claude-agent-ignored)))

(define (claude-agent-quota-slot minutes)
  (cond ((equal? minutes "300") "short")
        ((equal? minutes "10080") "long")
        (else "ignore")))

(define (claude-agent-fields)
  (list
    (cons 'label "Claude")
    (cons 'models claude-agent-models)
    (cons 'cache-seconds 3600)
    (cons 'process-launch claude-agent-launch)
    (cons 'process-select claude-agent-select)
    (cons 'process-resume claude-agent-resume)
    (cons 'process-input claude-agent-input)
    (cons 'process-event claude-agent-event)
    (cons 'quota-slot claude-agent-quota-slot)
    (cons 'status-endpoint #f)))

(register-provider-source "claude-agent" (lambda () (claude-agent-fields)))
