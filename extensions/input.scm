(define (render-prompt draft)
  (string-append draft "▏"))

(define (render-working state frame) "")

(define (scroll-text messages)
  (cond ((equal? messages "0") "↓ Scrolled up")
        ((equal? messages "1") "↓ 1 new message")
        (else (string-append "↓ " messages " new messages"))))

(define (render-scroll-label messages columns)
  (define text (scroll-text messages))
  (define full (string-append text " · Ctrl+End"))
  (ui-target (if (equal? messages "0") "input.scrolled" "input.scroll-label")
    (if (<= (string-length full) (string->number columns)) full text)))
