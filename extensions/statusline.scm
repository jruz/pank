(define (meter label value color)
  (define pct (max 0 (min 100 value)))
  (define filled (exact (ceiling (/ pct 10))))
  (string-append "  [[darkgray]]" label ": [[" color "]]" (make-string filled #\━)
    "[[darkgray]]" (make-string (- 10 filled) #\─) "[[reset]] "
    (number->string (exact (round pct))) "%"))

(define (context-meter usage model)
  (define context-budget (ui-field model "context"))
  (define input (ui-field usage "input"))
  (if (and input context-budget)
      (let ((pct (/ (* 100 (string->number input)) (string->number context-budget))))
        (string-append
          (meter "Context" pct (cond ((>= pct 75) "red") ((>= pct 50) "yellow") (else "cyan")))
          (if (ui-field usage "restored") " [[darkgray]]restored[[reset]]" "")))
      ""))

(define (quota-meter limits key label)
  (define window (ui-field limits key))
  (define used (and window (ui-field window "used")))
  (if used
      (let ((left (- 100 (string->number used))))
        (meter label left (cond ((< left 20) "red") ((<= left 40) "yellow") (else "cyan"))))
      ""))

(define (unread-messages facts)
  (define status (ui-field (ui-field facts "extensions") "messenger"))
  (define unread (and status (ui-field status "unread")))
  (if (and unread (not (equal? unread "0")))
      (string-append "  [[yellow]]Messages: " unread " unread[[reset]]")
      ""))

(define (render-statusline)
  (define facts (ui-snapshot))
  (define model (ui-field facts "model"))
  (define limits (ui-field facts "limits"))
  (string-append (ui-field facts "provider") "/"
    (ui-field model "name") ":" (ui-field model "effort")
    (context-meter (ui-field facts "usage") model)
    (quota-meter limits "short" "5h")
    (quota-meter limits "long" "7d")
    (unread-messages facts)))
