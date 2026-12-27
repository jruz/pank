(define deepseek-models (provider-models "deepseek"
  '(("deepseek-flash" 1048576 "none" "low" "high" "max")
    ("deepseek-v4-pro" 1048576 "none" "low" "high" "max"))))

(define (deepseek-typed? item type) (equal? (json-at item "/type") (json-string type)))
(define (deepseek-message? item) (not (equal? (json-at item "/role") "null")))

(define (deepseek-history-item item)
  (cond
    ((deepseek-typed? item "reasoning") #f)
    ((not (deepseek-typed? item "provider_block")) item)
    ((equal? (json-at item "/provider") (json-string "deepseek")) (json-text (json-at item "/block")))
    (else #f)))

(define (deepseek-settle id waiting) (filter (lambda (call) (not (equal? call id))) waiting))

(define (deepseek-order items waiting held ordered)
  (cond
    ((null? items) (reverse (append held ordered)))
    ((and (pair? waiting) (deepseek-message? (car items)))
      (deepseek-order (cdr items) waiting (cons (car items) held) ordered))
    ((deepseek-typed? (car items) "function_call")
      (deepseek-order (cdr items) (cons (json-at (car items) "/call_id") waiting) held (cons (car items) ordered)))
    ((deepseek-typed? (car items) "function_call_output")
      (deepseek-release (cdr items) (deepseek-settle (json-at (car items) "/call_id") waiting) held
        (cons (car items) ordered)))
    (else (deepseek-order (cdr items) waiting held (cons (car items) ordered)))))

(define (deepseek-release items waiting held ordered)
  (if (null? waiting)
      (deepseek-order items '() '() (append held ordered))
      (deepseek-order items waiting held ordered)))

(define (deepseek-input input)
  (define items (filter (lambda (item) item) (map deepseek-history-item (json-items input))))
  (json-array (deepseek-order items '() '() '())))

(define (deepseek-body model effort instructions input tools cache)
  (request-body model effort instructions (deepseek-input input) tools "null"))

(define (deepseek-item item)
  (cond
    ((deepseek-typed? item "reasoning")
      (string-append "{\"type\":\"provider_block\",\"provider\":\"deepseek\",\"block\":" (json-string item) "}"))
    ((deepseek-typed? item "message")
      (string-append "{\"type\":\"message\",\"role\":\"assistant\",\"content\":" (json-at item "/content") "}"))
    ((deepseek-typed? item "function_call")
      (string-append "{\"type\":\"function_call\",\"call_id\":" (json-at item "/call_id")
                     ",\"name\":" (json-at item "/name")
                     ",\"arguments\":" (json-at item "/arguments") "}"))
    (else item)))

(define (deepseek-fields)
  (list
    (cons 'label "DeepSeek")
    (cons 'models deepseek-models)
    (cons 'cache-seconds #f)
    (cons 'authentication '("bearer" "DEEPSEEK_API_KEY"))
    (cons 'endpoint "https://api.deepseek.com/responses")
    (cons 'headers '())
    (cons 'session-headers '())
    (cons 'request-body deepseek-body)
    (cons 'event-kind event-kind)
    (cons 'response-event response-event)
    (cons 'rejection rejection)
    (cons 'normalize-complete normalize-complete)
    (cons 'normalize-item deepseek-item)
    (cons 'quota-headers '())
    (cons 'quota-paths '())
    (cons 'status-endpoint #f)))

(register-provider-source "deepseek" (lambda () (deepseek-fields)))
