(define frames '("⠋" "⠙" "⠹" "⠸" "⠼" "⠴" "⠦" "⠧" "⠇" "⠏"))

(define (render-prompt draft)
  (string-append draft "▏"))

(define (render-working state frame)
  (cond ((equal? state "idle") "")
        ((equal? frame "") (ui-style "accent" "Working"))
        (else (ui-style "accent"
                (string-append (list-ref frames (modulo (string->number frame) (length frames))) " Working")))))

(define (scroll-text messages)
  (cond ((equal? messages "0") "↓ Scrolled up")
        ((equal? messages "1") "↓ 1 new message")
        (else (string-append "↓ " messages " new messages"))))

(define (render-scroll-label messages columns)
  (define text (scroll-text messages))
  (define full (string-append text " · Ctrl+End"))
  (ui-style (if (equal? messages "0") "warning" "accent")
    (if (<= (string-length full) (string->number columns)) full text)))
