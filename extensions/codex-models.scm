(define discovery-command "/codex-models")
(define discovery-provider "codex")
(define discovery-key "codex-models")
(define discovery-release-url "https://api.github.com/repos/openai/codex/releases/latest")
(define discovery-catalog-url "https://chatgpt.com/backend-api/codex/models?client_version=")
(define discovery-delays '(250 500 1000))
(define discovery-client "codex_cli_rs")
(define discovery-tag-prefix "rust-v")
(define discovery-retryable '("connection" "dns" "timeout"))

(define release-endpoint discovery-release-url)
(define catalog-endpoint discovery-catalog-url)
(define retry-delays discovery-delays)
(define client-version #f)
(define discovery-attempt #f)

(define (configure-discovery! release catalog delays)
  (set! release-endpoint release)
  (set! catalog-endpoint catalog)
  (set! retry-delays delays))

;; Requests

(define (request-release)
  (action-request discovery-key release-endpoint '("none")
    (list (list "Accept" "application/vnd.github+json")
          (list "User-Agent" discovery-client))))

(define (request-catalog)
  (action-request discovery-key (string-append catalog-endpoint client-version) '("chatgpt")
    (list (list "User-Agent" (string-append discovery-client "/" client-version))
          (list "originator" discovery-client))))

(define (request-stage) (if client-version (request-catalog) (request-release)))

(define (start-discovery)
  (set! client-version #f)
  (set! discovery-attempt 0)
  (list (action-notice "Refreshing Codex models...") (request-stage)))

(define (stop-discovery problem)
  (set! discovery-attempt #f)
  (action-notice (string-append "Codex models not refreshed: " problem)))

;; Failures

(define (discovery-source) (if client-version "model list" "Codex release"))

(define (discovery-problem event)
  (define failure (ui-field event "failure"))
  (define status (ui-field event "status"))
  (cond ((equal? failure "authentication") "ChatGPT login required")
        (status (string-append (discovery-source) " returned HTTP " status))
        (else (string-append (discovery-source) " request failed (" failure ")"))))

(define (transient? event)
  (define status (ui-field event "status"))
  (if status
      (or (member status '("408" "429")) (>= (string->number status) 500))
      (member (ui-field event "failure") discovery-retryable)))

(define (discovery-delay event)
  (define requested (ui-field event "retry_after"))
  (max (list-ref retry-delays discovery-attempt)
       (if requested (* 1000 (string->number requested)) 0)))

(define (retry-discovery event)
  (cond
    ((and (transient? event) (< discovery-attempt (length retry-delays)))
     (let ((milliseconds (discovery-delay event)))
       (set! discovery-attempt (+ discovery-attempt 1))
       (action-timer discovery-key milliseconds)))
    (else (stop-discovery (discovery-problem event)))))

;; Models are rows of name, context window and thinking levels.

(define (discovered-row entry)
  (append (list (ui-field entry "slug") (ui-field entry "context_window"))
    (map (lambda (level) (ui-field level "effort"))
      (or (ui-field entry "supported_reasoning_levels") '()))))

(define (usable-row? row)
  (and (null? (filter (lambda (field) (not (string? field))) row))
       (int? (string->number (cadr row)))
       (pair? (cddr row))))

(define (saved-rows)
  (define raw (saved-provider-models discovery-provider))
  (or (and raw (ui-json raw)) '()))

;; Report

(define (window-text tokens)
  (define count (string->number tokens))
  (if (equal? (modulo count 1000) 0)
      (string-append (number->string (quotient count 1000)) "k")
      tokens))

(define (row-changes before after)
  (append
    (if (equal? (cadr before) (cadr after)) '()
        (list (string-append (window-text (cadr before)) " -> " (window-text (cadr after)) " context")))
    (if (equal? (cddr before) (cddr after)) '()
        (list (string-append "levels " (string-join (cddr after) ", "))))))

(define (missing-rows rows others)
  (filter (lambda (row) (not (assoc (car row) others))) rows))

(define (updated-rows previous current)
  (filter (lambda (row)
      (define before (assoc (car row) previous))
      (and before (not (equal? before row))))
    current))

(define (count-text rows label)
  (if (null? rows) "" (string-append " · " (number->string (length rows)) " " label)))

(define (row-lines prefix rows)
  (apply string-append (map (lambda (row) (string-append "\n  " prefix " " (car row))) rows)))

(define (updated-lines previous rows)
  (apply string-append
    (map (lambda (row)
        (string-append "\n  " (car row) "  " (string-join (row-changes (assoc (car row) previous) row) "  ")))
      rows)))

(define (refresh-report previous current skipped)
  (define added (missing-rows current previous))
  (define removed (missing-rows previous current))
  (define updated (updated-rows previous current))
  (string-append
    (if (equal? previous current) "Codex models up to date" "Codex models refreshed")
    " · " (number->string (length current)) " available"
    (count-text added "added") (count-text removed "removed") (count-text updated "updated")
    (count-text skipped "skipped with invalid metadata")
    (row-lines "+" added) (row-lines "-" removed) (updated-lines previous updated)))

;; Responses

(define (release-version body)
  (define tag (and (list? body) (ui-field body "tag_name")))
  (if (and tag (ui-prefix tag discovery-tag-prefix))
      (trim-start-matches tag discovery-tag-prefix)
      #f))

(define (receive-release body)
  (define version (release-version body))
  (cond
    (version
      (set! client-version version)
      (set! discovery-attempt 0)
      (request-stage))
    (else (stop-discovery "invalid Codex release metadata"))))

(define (publish-models current skipped)
  (define previous (saved-rows))
  (unless (equal? previous current)
    (save-provider-models discovery-provider (json-array (map json-strings current))))
  (set! discovery-attempt #f)
  (action-notice (refresh-report previous current skipped)))

(define (receive-catalog body)
  (define entries (or (and (list? body) (ui-field body "models")) '()))
  (define rows
    (map discovered-row (filter (lambda (entry) (ui-field entry "supported_in_api")) entries)))
  (define usable (filter usable-row? rows))
  (define skipped (filter (lambda (row) (not (usable-row? row))) rows))
  (if (null? usable)
      (stop-discovery "no usable models in the model list")
      (publish-models usable skipped)))

(define (receive-response event)
  (define body (ui-field event "body"))
  (cond ((ui-field event "failure") (retry-discovery event))
        (client-version (receive-catalog body))
        (else (receive-release body))))

(define (discovery-event event)
  (define name (ui-field event "name"))
  (cond
    ((equal? name "command")
     (if (equal? (ui-field event "command") discovery-command) (start-discovery) #f))
    ((not (and discovery-attempt (equal? (ui-field event "key") discovery-key))) #f)
    ((equal? name "timer") (request-stage))
    (else (receive-response event))))
