(define mcp-startup 30000)
(define mcp-fields '(name command keys url authentication headers))
(define mcp-name-characters
  "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")

(define (mcp-field server name otherwise)
  (define field (assoc name server))
  (if field (cadr field) otherwise))

(define (mcp-name server)
  (define name (mcp-field server 'name #f))
  (unless (string? name) (error "mcp-servers: expected a name for every server"))
  name)

(define (validate-mcp-fields server)
  (for-each
    (lambda (field)
      (unless (member (car field) mcp-fields)
        (error (string-append "mcp-servers: unknown field " (symbol->string (car field))
                              " for " (mcp-name server)))))
    server))

(define (mcp-connection server)
  (define command (mcp-field server 'command #f))
  (define url (mcp-field server 'url #f))
  (cond
    ((and command (not url))
      (mcp-process (car command) (cdr command) (mcp-field server 'keys '())))
    ((and url (not command))
      (mcp-remote url (mcp-field server 'authentication '("none")) (mcp-field server 'headers '())))
    (else (error (string-append "mcp-servers: expected either command or url for "
                                (mcp-name server))))))

(define (mcp-name-character character)
  (define text (string character))
  (if (string-contains? mcp-name-characters text) text "_"))

(define (mcp-tool-name server tool)
  (string-join (map mcp-name-character (string->list (string-append server "_" tool))) ""))

(define (mcp-parameters schema)
  (cond
    ((equal? schema "{}") "{\"type\":\"object\",\"properties\":{}}")
    ((equal? (json-at schema "/properties") "null")
      (string-append "{\"properties\":{}," (substring schema 1 (string-length schema))))
    (else schema)))

(define (mcp-description tool)
  (define description (json-at tool "/description"))
  (if (equal? description "null") "" (json-text description)))

(define (mcp-definition server tool)
  (tool-definition (mcp-tool-name server (json-text (json-at tool "/name")))
    (mcp-description tool)
    (mcp-parameters (json-at tool "/inputSchema"))))

(define (mcp-definitions server)
  (lambda (tools)
    (json-array (map (lambda (tool) (mcp-definition server tool)) (json-items tools)))))

(define (mcp-block-text block)
  (define kind (json-text (json-at block "/type")))
  (define embedded (json-at block "/resource/text"))
  (cond
    ((equal? kind "text") (json-text (json-at block "/text")))
    ((equal? kind "resource_link") (json-text (json-at block "/uri")))
    ((not (equal? embedded "null")) (json-text embedded))
    (else (string-append "[" kind " content omitted]"))))

(define (mcp-result-text result)
  (define blocks (json-items (json-at result "/content")))
  (if (null? blocks)
      (json-at result "/structuredContent")
      (string-join (map mcp-block-text blocks) "\n")))

(define (mcp-response server)
  (lambda (result)
    (define text (mcp-result-text result))
    (if (equal? (json-at result "/isError") "true")
        (error (string-append server ": " text))
        text)))

(define (register-declared-server server)
  (define name (mcp-name server))
  (validate-mcp-fields server)
  (register-mcp-server name (mcp-tool-name name "") mcp-startup (mcp-connection server)
    (mcp-definitions name) (mcp-response name)))
