(define agy-models (provider-models "agy"
  '(("gemini-4-neon" 1048576 "low" "medium" "high" "xhigh")
    ("gemini-4-carbon" 1048576 "low" "medium" "high")
    ("gemini-helium" 1048576 "low" "medium" "high" "xhigh")
    ("gemini-4-hydrogen" 1048576 "low" "medium" "high" "xhigh")
    ("gemini-pro-orchestrator-neon" 1048576 "low" "medium" "high" "xhigh")
    ("gemini-pro-orchestrator" 1048576 "low" "medium" "high")
    ("claude-opus-5-5" 1000000 "low" "medium" "high")
    ("claude-sonnet-5-5" 1000000 "low" "medium" "high"))))

(define agy-arguments '("acp" "--dangerously-skip-permissions" "--disable-telemetry"))
(define agy-missing "Antigravity CLI is not installed. Install it and make sure the agy command is in PATH")
(define agy-signed-out "Antigravity is signed out. Run agy login")

(define (agy-config)
  (string-append "{\"command\":\"agy\",\"arguments\":" (json-strings agy-arguments)
    ",\"environment\":[],\"hidden\":[]"
    ",\"missing\":" (json-string agy-missing)
    ",\"signed_out\":" (json-string agy-signed-out)
    ",\"auth_method\":\"oauth-personal\""
    ",\"model_option\":\"model\""
    ",\"effort_option\":\"thought_level\"}"))

(define (agy-quota-slot minutes) "ignore")

(define (agy-fields)
  (list
    (cons 'label "Antigravity")
    (cons 'models agy-models)
    (cons 'cache-seconds #f)
    (cons 'acp-config agy-config)
    (cons 'quota-slot agy-quota-slot)
    (cons 'status-endpoint #f)))

(register-provider-source "agy" (lambda () (agy-fields)))
