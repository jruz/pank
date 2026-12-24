(define provider-registry '())

(define (registered-fields name)
  (define entry (assoc name provider-registry))
  (if entry (cdr entry) '()))

(define (register-provider name fields)
  (define combined (append fields (registered-fields name)))
  (define others (filter (lambda (entry) (not (equal? (car entry) name))) provider-registry))
  (set! provider-registry (append others (list (cons name combined)))))

(define (provider-fields name)
  (define fields (registered-fields name))
  (when (null? fields)
    (error (string-append "unknown provider " name ", expected one of: "
                          (string-join (map car provider-registry) ", "))))
  fields)

(define (provider-field name key)
  (define field (assoc key (provider-fields name)))
  (unless field
    (error (string-append "provider " name " does not define " (symbol->string key))))
  (cdr field))

(define (provider-call name operation . arguments)
  (apply (provider-field name (string->symbol operation)) arguments))

(define (provider-label name) (provider-field name 'label))

(define (json-array items) (string-append "[" (string-join items ",") "]"))
(define (json-strings items) (json-array (map json-string items)))

(define (authentication-policy strategy)
  (if (null? (cdr strategy))
      (json-string (car strategy))
      (string-append "{" (json-string (car strategy)) ":" (json-string (cadr strategy)) "}")))

(define (provider-transport name)
  (string-append "{\"endpoint\":" (json-string (provider-field name 'endpoint))
                 ",\"authentication\":" (authentication-policy (provider-field name 'authentication))
                 ",\"headers\":" (json-array (map json-strings (provider-field name 'headers)))
                 ",\"session_headers\":" (json-strings (provider-field name 'session-headers)) "}"))

(define (provider-quota name)
  (string-append "{\"headers\":" (json-array (map json-strings (provider-field name 'quota-headers)))
                 ",\"paths\":" (json-strings (provider-field name 'quota-paths)) "}"))

(define (provider-status name)
  (define endpoint (provider-field name 'status-endpoint))
  (if endpoint (json-string endpoint) "null"))
