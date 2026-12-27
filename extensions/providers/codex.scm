(define (codex-model name window effort extra . defaults)
  (append (list name (list "context" window) '("maximum" "872000")
    (list "effort" effort)
    (append '("levels" "low" "medium" "high" "xhigh" "max") extra)
    '("reasoning-summary" "none") '("summaries" "none" "auto" "concise" "detailed")
    '("verbosity" "low") '("verbosities" "low" "medium" "high")
    '("tiers" "priority")) defaults))

(define codex-models (provider-models "codex"
  (list
    (codex-model "gpt-6.3-astra" "272000" "low" '("ultra" "persistent"))
    (codex-model "gpt-6.2-astra" "272000" "low" '("ultra"))
    (codex-model "gpt-6.2-sol" "500000" "low" '("ultra"))
    '("gpt-reserve" ("maximum" "872000") ("levels" "low" "medium" "high" "xhigh" "max"))
    (codex-model "gpt-6.1-terra" "500000" "low" '("ultra"))
    (codex-model "gpt-6.1-sol" "500000" "low" '("ultra"))
    (codex-model "gpt-6-astra" "272000" "low" '("ultra"))
    (codex-model "gpt-6-sol" "272000" "medium" '("ultra") '("service-tier" "priority"))
    (codex-model "gpt-6-luna" "272000" "medium" '() '("service-tier" "priority"))
    (codex-model "gpt-5.6-sol" "272000" "low" '("ultra"))
    (codex-model "gpt-5.6-terra" "272000" "medium" '("ultra"))
    (codex-model "gpt-5.6-luna" "272000" "medium" '())
    (codex-model "codex-auto-review" "272000" "medium" '()))))

(define (codex-fast properties)
  (define tiers (assoc "tiers" properties))
  (and tiers (member "priority" (cdr tiers)) '(service-tier "priority")))

(define (codex-options settings)
  (define (optional path prefix suffix)
    (define value (json-at settings path))
    (if (equal? value "null") "" (string-append prefix value suffix)))
  (define summary (json-at settings "/reasoning-summary/value"))
  (list
    (if (member summary '("null" "\"none\"")) "" (string-append ",\"summary\":" summary))
    (string-append (optional "/verbosity/value" ",\"text\":{\"verbosity\":" "}")
                   (optional "/service-tier/value" ",\"service_tier\":" ""))))

(define (codex-response-event type)
  (if (equal? type "codex.rate_limits") "limits /rate_limits" (response-event type)))

(define (codex-reset-time failure now)
  (define remaining (json-at failure "/resets_in_seconds"))
  (define moment (json-at failure "/resets_at"))
  (cond
    ((not (equal? remaining "null")) (+ (string->number now) (string->number remaining)))
    ((equal? moment "null") #f)
    (else (string->number moment))))

(define (codex-duration seconds)
  (define minutes (quotient seconds 60))
  (define hours (quotient minutes 60))
  (define (pair major major-unit minor minor-unit)
    (string-append (number->string major) major-unit
      (if (zero? minor) "" (string-append " " (number->string minor) minor-unit))))
  (cond
    ((< minutes 1) "less than a minute")
    ((< hours 1) (pair minutes "m" 0 ""))
    ((< hours 24) (pair hours "h" (modulo minutes 60) "m"))
    (else (pair (quotient hours 24) "d" (modulo hours 24) "h"))))

(define (codex-rejection status body now)
  (define failure (json-at (json-document body) "/error"))
  (define limited (equal? (json-at failure "/type") "\"usage_limit_reached\""))
  (define resets-at (and limited (codex-reset-time failure now)))
  (cond
    ((not limited) (rejection status body now))
    (resets-at
      (usage-limited
        (string-append "Codex usage limit reached, resets in "
          (codex-duration (- resets-at (string->number now))))
        resets-at))
    (else (usage-limited "Codex usage limit reached" #f))))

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
    (cons 'fast codex-fast)
    (cons 'request-options codex-options)
    (cons 'event-kind event-kind)
    (cons 'response-event codex-response-event)
    (cons 'rejection codex-rejection)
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
