(define frames '("⠋" "⠙" "⠹" "⠸" "⠼" "⠴" "⠦" "⠧" "⠇" "⠏"))

(define (column row n singular plural)
  (if (equal? n "0") row
    (string-append row (if (equal? row "") "" "  │  ") n " "
      (if (equal? n "1") singular plural))))

(define (render-activityline state frame processes agents)
  (define working
    (cond
      ((equal? state "idle") "")
      ((equal? frame "") "Working")
      (else (string-append (list-ref frames (modulo (string->number frame) (length frames))) " Working"))))
  (define jobs (column working processes "process" "processes"))
  (define row (column jobs agents "subagent" "subagents"))
  (if (equal? row "") "" (string-append "cyan " row)))
