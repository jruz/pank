(define provider-registry '())

(define (registered-sources name)
  (define entry (assoc name provider-registry))
  (if entry (cdr entry) '()))

(define (registered-fields name)
  (apply append (map (lambda (source) (source)) (registered-sources name))))

(define (register-provider-source name source)
  (define sources (cons source (registered-sources name)))
  (define others (filter (lambda (entry) (not (equal? (car entry) name))) provider-registry))
  (set! provider-registry (append others (list (cons name sources)))))

(define (register-provider name fields)
  (register-provider-source name (lambda () fields)))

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

(define request-fields (make-parameter #f))
(define (provider-request name settings . arguments)
  (define options (assoc 'request-options (provider-fields name)))
  (define fields (and options ((cdr options) settings)))
  (parameterize ((request-fields fields))
    (apply (provider-field name 'request-body) arguments)))

(define (provider-tool-parts name raw)
  (define render (assoc 'tool-parts (provider-fields name)))
  (define (text part)
    (if (equal? (json-at part "/type") "\"text\"")
        (json-text (json-at part "/text"))
        (string-append "Image omitted: " name " does not support image tool results.")))
  (define parts (json-items raw))
  (if render ((cdr render) parts) (json-string (string-join (map text parts) "\n"))))

(define (provider-label name) (provider-field name 'label))

(define (saved-model row)
  (if (pair? (cadr row)) row
      (cons (car row) (cons (string->number (cadr row)) (cddr row)))))

(define restored-models '())

(define (provider-models name bundled)
  (define restored (assoc name restored-models))
  (if restored (cdr restored) bundled))

(define (restore-models name raw)
  (define rows (ui-json raw))
  (unless (pair? rows)
    (error (string-append "invalid saved models for " name)))
  (set! restored-models (cons (cons name (map saved-model rows)) restored-models)))

(define (provider-cache-seconds name)
  (define seconds (provider-field name 'cache-seconds))
  (and seconds (number->string seconds)))

(define (provider-transport name)
  (define endpoint (provider-field name 'endpoint))
  (transport-policy (if (string? endpoint) endpoint (endpoint)) (provider-field name 'authentication)
    (provider-field name 'headers) (provider-field name 'session-headers)))

(define (provider-quota name)
  (string-append "{\"headers\":" (json-array (map json-strings (provider-field name 'quota-headers)))
                 ",\"paths\":" (json-strings (provider-field name 'quota-paths)) "}"))

(define (provider-process name)
  (if (assoc 'process-launch (provider-fields name)) "true" "false"))

(define (provider-acp-usage name metadata)
  (define decoder (assoc 'acp-usage (provider-fields name)))
  (if decoder ((cdr decoder) metadata) "null"))

(define (provider-acp name)
  (if (assoc 'acp-config (provider-fields name)) "true" "false"))

(define (acp-mcp-field server key)
  (define entry (assoc key server))
  (and entry (cadr entry)))

(define (acp-mcp-headers pairs)
  (if (pair? pairs) (json-array (map json-strings pairs)) "null"))

(define (acp-mcp-server server)
  (define name (acp-mcp-field server 'name))
  (define command (acp-mcp-field server 'command))
  (define url (acp-mcp-field server 'url))
  (define headers (acp-mcp-field server 'headers))
  (string-append "{\"name\":" (json-string name)
    ",\"command\":" (if (pair? command) (json-string (car command)) "null")
    ",\"args\":" (if (pair? command) (json-strings (cdr command)) "null")
    ",\"url\":" (if (string? url) (json-string url) "null")
    ",\"headers\":" (acp-mcp-headers headers) "}"))

(define (acp-mcp-servers servers)
  (if (pair? servers)
      (json-array (map acp-mcp-server servers))
      "[]"))

(define (provider-status name)
  (define endpoint (provider-field name 'status-endpoint))
  (if endpoint (json-string endpoint) "null"))
