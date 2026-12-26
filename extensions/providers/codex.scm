(define codex-models (provider-models "codex"
  '(("gpt-6.3-astra" 872000 "low" "medium" "high" "xhigh" "max" "ultra" "persistent")
    ("gpt-6.2-astra" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-6.2-sol" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-reserve" 872000 "low" "medium" "high" "xhigh" "max")
    ("gpt-6.1-terra" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-6.1-sol" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-6-astra" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-6-sol" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-6-luna" 872000 "low" "medium" "high" "xhigh" "max")
    ("gpt-5.6-sol" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-5.6-terra" 872000 "low" "medium" "high" "xhigh" "max" "ultra")
    ("gpt-5.6-luna" 872000 "low" "medium" "high" "xhigh" "max")
    ("codex-auto-review" 872000 "low" "medium" "high" "xhigh" "max"))))

(define (codex-response-event type)
  (if (equal? type "codex.rate_limits") "limits /rate_limits" (response-event type)))

(define (codex-limits payload) payload)

(define (codex-quota-slot minutes)
  (cond ((equal? minutes "300") "short")
        ((equal? minutes "10080") "long")
        (else "ignore")))

(define (codex-status-window raw path)
  (define data (json-at raw path))
  (if (equal? data "null") #f
      (string-append "{\"window_minutes\":"
        (number->string (quotient (string->number (json-at data "/limit_window_seconds")) 60))
        ",\"used_percent\":" (json-at data "/used_percent")
        ",\"reset_at\":" (json-at data "/reset_at") "}")))

(define (codex-status-windows raw)
  (json-array (filter (lambda (window) window)
    (list (codex-status-window raw "/rate_limit/primary_window")
          (codex-status-window raw "/rate_limit/secondary_window")))))

(define (codex-fields)
  (list
    (cons 'label "Codex")
    (cons 'models codex-models)
    (cons 'cache-seconds 1800)
    (cons 'authentication '("chatgpt"))
    (cons 'endpoint "https://chatgpt.com/backend-api/codex/responses")
    (cons 'headers '(("OpenAI-Beta" "responses=experimental")))
    (cons 'session-headers '("session-id" "thread-id"))
    (cons 'request-body request-body)
    (cons 'event-kind event-kind)
    (cons 'response-event codex-response-event)
    (cons 'normalize-complete normalize-complete)
    (cons 'normalize-item normalize-item)
    (cons 'normalize-limits codex-limits)
    (cons 'quota-headers
      '(("x-codex-primary-window-minutes" "x-codex-primary-used-percent" "x-codex-primary-reset-at")
        ("x-codex-secondary-window-minutes" "x-codex-secondary-used-percent" "x-codex-secondary-reset-at")))
    (cons 'quota-paths '("/primary" "/secondary"))
    (cons 'quota-slot codex-quota-slot)
    (cons 'status-endpoint "https://chatgpt.com/backend-api/wham/usage")
    (cons 'status-windows codex-status-windows)))

(register-provider-source "codex" (lambda () (codex-fields)))
