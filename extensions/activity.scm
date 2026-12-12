(define frames '("⠋" "⠙" "⠹" "⠸" "⠼" "⠴" "⠦" "⠧" "⠇" "⠏"))

(define (render-activity state frame queued order)
  (define working
    (cond
      ((equal? state "idle") "")
      ((equal? frame "") "cyan Working")
      (else (string-append "cyan " (list-ref frames (modulo (string->number frame) (length frames))) " Working"))))
  (define pending (string-append "yellow Queued " queued))
  (cond
    ((equal? queued "0") working)
    ((equal? working "") pending)
    ((equal? order "above") (string-append pending "\n" working))
    (else (string-append working "\n" pending))))
