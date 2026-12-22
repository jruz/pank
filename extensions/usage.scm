(define context-budget 400000)
(define (worker-limit count)
  (if (>= (percent (string->number count) context-budget) 75) "stop" "continue"))

(define (usage-report summary count requests)
  (define remaining (if (equal? count "") "--"
    (number->string (max 0 (- context-budget (string->number count))))))
  (string-append summary "\nLast request: " remaining " input tokens left against Pank's "
    (number->string context-budget) " budget.\n" requests))

(define (nearest n) (exact (floor (+ n 0.5))))
(define (percent part total) (if (= total 0) 0 (/ (* part 100) total)))
