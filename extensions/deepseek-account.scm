(define deepseek-usage
  "Use /deepseek status | balance | models | endpoint [trusted base URL | reset]")

(define (deepseek-show-endpoint)
  (action-notice (string-append "DeepSeek endpoint: " (deepseek-endpoint))))

(define (deepseek-change-endpoint target)
  (cond
    ((equal? target "reset")
     (reset-provider-base "deepseek")
     (deepseek-show-endpoint))
    ((save-provider-base "deepseek" (trim-end-matches (trim-end-matches target "/") "/responses"))
     (deepseek-show-endpoint))
    (else (action-notice "Use a trusted HTTPS base URL without credentials, query or fragment. HTTP is allowed on loopback only."))))

(define (deepseek-request operation path progress)
  (define base (deepseek-base))
  (list (action-notice progress)
    (action-request (string-append "deepseek:" operation ":" base)
      (string-append base path) deepseek-authentication '())))

(define (deepseek-command args)
  (cond
    ((member args '("" "status" "balance")) (deepseek-request "account" "/user/balance" "Checking DeepSeek account..."))
    ((member args '("models" "models refresh")) (deepseek-request "models" "/models" "Refreshing DeepSeek models..."))
    ((equal? args "endpoint") (deepseek-show-endpoint))
    ((ui-prefix args "endpoint ") (deepseek-change-endpoint (trim-start-matches args "endpoint ")))
    (else (action-notice deepseek-usage))))

(define (deepseek-field fields key)
  (and (list? fields)
       (null? (filter (lambda (item) (not (and (list? item) (= (length item) 2)))) fields))
       (ui-field fields key)))

(define (deepseek-token? text alphabet)
  (and (string? text) (not (equal? text ""))
       (null? (filter (lambda (ch) (not (string-contains? alphabet (string ch)))) (string->list text)))))

(define (deepseek-balance entry)
  (define amount (deepseek-field entry "total_balance"))
  (define currency (deepseek-field entry "currency"))
  (and (deepseek-token? amount "0123456789.-") (string->number amount)
       (deepseek-token? currency "ABCDEFGHIJKLMNOPQRSTUVWXYZ") (= (string-length currency) 3)
       (string-append amount " " currency)))

(define (deepseek-account body)
  (define entries (deepseek-field body "balance_infos"))
  (define balances (and (list? entries) (map deepseek-balance entries)))
  (define availability (and (list? entries) (assoc "is_available" body)))
  (if (and availability (boolean? (cadr availability)))
      (action-notice (string-append "DeepSeek account: "
        (if (cadr availability) "available" "unavailable")
        "\nRemaining balance: " (if (and (pair? balances) (not (member #f balances)))
                                     (string-join balances ", ") "not reported")
        "\nEndpoint: " (deepseek-endpoint)))
      (action-notice "DeepSeek returned invalid account or balance data.")))

(define (deepseek-id entry)
  (define id (deepseek-field entry "id"))
  (and (deepseek-token? id "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_.") id))

(define (deepseek-distinct ids)
  (reverse (foldl (lambda (id known) (if (member id known) known (cons id known))) '() ids)))

(define (deepseek-save-models ids)
  (define (encode id)
    (define row (deepseek-model id))
    (json-strings (cons id (cons (number->string (cadr row)) (cddr row)))))
  (define bundled (map car deepseek-bundled))
  (define missing (filter (lambda (id) (not (member id ids))) bundled))
  (save-provider-models "deepseek" (json-array (map encode (append ids missing))))
  (action-notice (string-append "DeepSeek models refreshed: " (string-join ids ", "))))

(define (deepseek-catalog body)
  (define entries (deepseek-field body "data"))
  (define ids (and (list? entries) (map deepseek-id entries)))
  (if (and (pair? ids) (not (member #f ids)))
      (deepseek-save-models (deepseek-distinct ids))
      (action-notice "DeepSeek models not refreshed: invalid or empty model list.")))

(define (deepseek-response event)
  (define key (ui-field event "key"))
  (define status (ui-field event "status"))
  (define failure (ui-field event "failure"))
  (define base (deepseek-base))
  (cond
    ((not (member key (list (string-append "deepseek:account:" base) (string-append "deepseek:models:" base))))
     (action-notice "DeepSeek endpoint changed. Repeat the request."))
    ((or (equal? failure "authentication") (member status '("401" "403")))
     (action-notice "DeepSeek authentication failed. Check DEEPSEEK_API_KEY."))
    (failure (action-notice (string-append "DeepSeek request failed: " (if status (string-append "HTTP " status) failure))))
    ((ui-prefix key "deepseek:account:") (deepseek-account (ui-field event "body")))
    (else (deepseek-catalog (ui-field event "body")))))

(on "command" (lambda (event)
  (and (equal? (ui-field event "command") "/deepseek") (deepseek-command (ui-field event "arguments")))))
(on "response" (lambda (event)
  (and (ui-prefix (ui-field event "key") "deepseek:") (deepseek-response event))))
