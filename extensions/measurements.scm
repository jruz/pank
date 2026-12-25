(define (find-measurement measurements matches?)
  (cond ((null? measurements) #f)
        ((matches? (car measurements)) (car measurements))
        (else (find-measurement (cdr measurements) matches?))))

(define (measurement-usage facts)
  (define data (ui-field facts "measurements"))
  (define model (ui-field (ui-field facts "model") "name"))
  (define provider (ui-field facts "provider"))
  (define request
    (find-measurement (ui-field data "requests")
      (lambda (item)
        (and (equal? provider (ui-field item "provider"))
             (equal? model (ui-field item "model"))))))
  (list (list "input" (ui-field data "input"))
        (list "restored" (ui-field data "restored"))
        (list "cache-restored" (and request (ui-field request "restored")))
        (list "missed" (and request (ui-field request "missed")))
        (list "cached" (and request (ui-field request "cached")))
        (list "cache-input" (and request (ui-field request "input")))))

(define (measurement-limit facts key)
  (define data (ui-field facts "measurements"))
  (define provider (ui-field facts "provider"))
  (define measurement
    (find-measurement (ui-field data "quotas")
      (lambda (item)
        (and (equal? provider (ui-field item "provider"))
             (ui-field item key)))))
  (define window (and measurement (ui-field measurement key)))
  (define reset (and window (ui-field window "reset_at")))
  (define now (ui-field facts "time"))
  (and window
    (list (list "used" (ui-field window "used_percent"))
          (list "minutes"
            (and reset now
              (number->string (exact (ceiling (/ (max 0 (- (string->number reset) (string->number now))) 60)))))))))

(define (measurement-account facts)
  (define selected (ui-field (ui-field facts "extensions") "account"))
  (if (and selected (equal? (ui-field selected "provider") (ui-field facts "provider")))
      (ui-field selected "active")
      (ui-field facts "account")))

(define (ui-snapshot)
  (define facts (ui-measurements))
  (if facts
      (append (list (list "account" (measurement-account facts))) facts
        (list (list "usage" (measurement-usage facts))
              (list "limits" (list (list "short" (measurement-limit facts "short"))
                                   (list "long" (measurement-limit facts "long"))))))
      #f))
