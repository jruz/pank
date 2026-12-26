(define (message-rows color content)
  (if (equal? content "") ""
    (apply string-append
      (map (lambda (line) (string-append color " " line "\n"))
        (ui-split content "\n")))))

(define cache-warning-seconds 300)

(define (cache-countdown seconds)
  (define rest (number->string (modulo seconds 60)))
  (string-append (number->string (quotient seconds 60)) ":"
    (if (= (string-length rest) 1) "0" "") rest))

(define (cache-age seconds)
  (define (ago size unit) (string-append (number->string (quotient seconds size)) unit " ago"))
  (cond ((< seconds 60) (ago 1 "s"))
        ((< seconds 3600) (ago 60 "m"))
        ((< seconds 86400) (ago 3600 "h"))
        (else (ago 86400 "d"))))

(define (cache-left facts)
  (define lifetime (ui-field (ui-field facts "model") "cache-seconds"))
  (define sent (ui-field (ui-field facts "usage") "sent"))
  (define now (ui-field facts "time"))
  (and lifetime sent now
    (- (+ (string->number sent) (string->number lifetime)) (string->number now))))

(define (cache-warning facts)
  (define idle (and facts (equal? (ui-field (ui-field facts "session") "state") "idle")))
  (define left (and idle (cache-left facts)))
  (cond ((or (not left) (> left cache-warning-seconds)) "")
        ((> left 0) (string-append "Prompt cache expires in " (cache-countdown left)))
        (else (string-append "Prompt cache expired " (cache-age (- left))
                ". Use /reference-this to continue in a fresh session."))))

(define (render-messages feedback hints errors)
  (string-append
    (message-rows "messages.hint" hints)
    (message-rows "messages.error" errors)
    (message-rows "messages.cache" (cache-warning (ui-snapshot)))
    (message-rows "messages.hint" feedback)))
