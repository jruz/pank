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

(define (saved-model row)
  (cons (car row) (cons (string->number (cadr row)) (cddr row))))

(define (restore-models name raw)
  (define rows (ui-json raw))
  (unless (pair? rows)
    (error (string-append "invalid saved models for " name)))
  (register-provider name (list (cons 'models (map saved-model rows)))))

(define (provider-transport name)
  (transport-policy (provider-field name 'endpoint) (provider-field name 'authentication)
    (provider-field name 'headers) (provider-field name 'session-headers)))

(define (provider-quota name)
  (string-append "{\"headers\":" (json-array (map json-strings (provider-field name 'quota-headers)))
                 ",\"paths\":" (json-strings (provider-field name 'quota-paths)) "}"))

(define (provider-status name)
  (define endpoint (provider-field name 'status-endpoint))
  (if endpoint (json-string endpoint) "null"))
