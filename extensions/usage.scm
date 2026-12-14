(define context-budget 400000)
(define (context-level pct)
  (cond ((not pct) "dim") ((>= pct 75) "error") ((>= pct 50) "warning") (else "success")))
(define (worker-limit count)
  (if (equal? (context-level (percent (string->number count) context-budget)) "error") "stop" "continue"))
(define (worker-context count)
  (define used (percent (string->number count) context-budget))
  (define level (context-level used))
  (define style (cond ((equal? level "warning") "number") ((equal? level "success") "string") (else level)))
  (string-append style "\nContext: " (number->string (nearest (max 0 (- 100 used)))) "% remaining"))

(define (usage-report summary count requests)
  (define remaining (if (equal? count "") "--"
    (number->string (max 0 (- context-budget (string->number count))))))
  (string-append summary "\nLast request: " remaining " input tokens left against Pank's "
    (number->string context-budget) " budget.\n" requests))

(define (nearest n) (exact (floor (+ n 0.5))))
(define (percent part total) (if (= total 0) 0 (/ (* part 100) total)))
