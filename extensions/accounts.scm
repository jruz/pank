(define account-command "/account")
(define account-provider "codex")
(define account-follow-up "continue")
(define account-active #f)

(define (account-fact active)
  (action-fact "account"
    (string-append "{\"provider\":" (json-string account-provider)
      ",\"active\":" (json-string active) "}")))

(define (show-account! active)
  (define replaced account-active)
  (set! account-active active)
  (if replaced
      (list (account-fact active) (action-refresh-quotas account-provider))
      (list (account-fact active))))

(define (observe-account)
  (define accounts (chatgpt-accounts))
  (define active (and accounts (ui-field accounts "active")))
  (if (or (not active) (equal? active account-active)) #f (show-account! active)))

(define (following-account names active)
  (define later (cdr (member active names)))
  (if (null? later) (car names) (car later)))

(define (account-continuation)
  (define facts (ui-snapshot))
  (define session (ui-field facts "session"))
  (if (and account-follow-up (ui-field session "has-user-input") (null? (ui-field facts "pauses")))
      (list (action-submit account-follow-up))
      '()))

(define (switch-account active target)
  (chatgpt-select-account target)
  (set! account-active active)
  (append (show-account! target)
    (list (action-notice (string-append "Account switched: " active " -> " target)))
    (account-continuation)))

(define (select-account accounts requested)
  (define active (ui-field accounts "active"))
  (define names (ui-field accounts "names"))
  (define target (if (equal? requested "") (following-account names active) requested))
  (cond
    ((not (member target names))
     (action-notice (string-append "Unknown account " target ". Saved accounts: " (string-join names ", "))))
    ((equal? target active)
     (action-notice (string-append "Account " active " is already active.")))
    (else (switch-account active target))))

(define (run-account-command requested)
  (define accounts (chatgpt-accounts))
  (if accounts
      (select-account accounts requested)
      (action-notice "No saved accounts. Add accounts to auth.json first.")))

(define (account-event event)
  (cond
    ((not (equal? (ui-field event "name") "command")) (observe-account))
    ((equal? (ui-field event "command") account-command)
     (run-account-command (ui-field event "arguments")))
    (else #f)))
