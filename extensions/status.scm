;; Pi-style footer. Each bar is ten cells; columns start at 0, 35, and 57.
(define context-budget 400000)

(define (usage-report summary count requests)
  (define remaining (if (equal? count "") "--"
    (number->string (max 0 (- context-budget (string->number count))))))
  (string-append summary "\nLast request: " remaining " input tokens left against Pank's "
    (number->string context-budget) " budget.\n" requests))

(define (paint role value)
  (define palette (list (list "accent" "cyan") (list "success" "green") (list "warning" "yellow") (list "error" "red") (list "dim" "darkgray")))
  (string-append "[[" (cadr (assoc role palette)) "]]" value "[[reset]]"))
(define (muted value) (paint "dim" value))
(define (spaces n) (make-string (max 0 n) #\space))
(define (pad value width) (string-append value (spaces (- width (string-length value)))))
(define (numeric s) (if (equal? s "") #f (string->number s)))
(define (nearest n) (exact (floor (+ n 0.5))))
(define (percent part total) (if (= total 0) 0 (/ (* part 100) total)))
(define (share pct)
  (let ((value (string-append (number->string (nearest (min 100 pct))) "%")))
    (string-append (spaces (- 3 (string-length value))) value)))
(define (tokens n)
  (if (< n 1000) (number->string n)
      (string-append (number->string (quotient (+ n 500) 1000)) "k")))
(define (bar pct role)
  (let ((n (if pct (min 10 (exact (ceiling (/ pct 10)))) 0)))
    (string-append (paint role (make-string n #\━)) (muted (make-string (- 10 n) #\─)))))
(define (meter label pct role details)
  (string-append (muted label) (bar pct role) " " (pad details 15)))
(define (detail pct n)
  (if pct (string-append (share pct) (if (= n 0) "" (string-append " (" (tokens n) ")"))) "--"))
(define (duration minutes)
  (define (unit n suffix) (string-append (number->string n) suffix))
  (define (extra n suffix) (if (= n 0) "" (string-append " " (unit n suffix))))
  (cond ((not minutes) "--")
        ((< minutes 60) (unit minutes "m"))
        ((< minutes 1440) (string-append (unit (quotient minutes 60) "h") (extra (modulo minutes 60) "m")))
        (else (string-append (unit (quotient minutes 1440) "d") (extra (modulo (quotient minutes 60) 24) "h")))))
(define (quota label used reset)
  (let* ((pct (and used (max 0 (min 100 (- 100 used)))))
         (color (cond ((not pct) "dim") ((< pct 20) "error") ((<= pct 40) "warning") (else "success"))))
    (string-append (muted label) (bar pct color)
      (if pct (string-append " " (share pct) " (" (duration reset) ")") ""))))

(define (render-dashboard model state effort path input cached completed total short short-reset long long-reset account)
  (let* ((count (numeric input)) (hits (numeric cached))
         (context (and count (percent count context-budget)))
         (cache (and count hits (percent hits count)))
         (tasks (numeric total)) (done (numeric completed))
         (plan (and tasks (if (= tasks 0) 100 (percent done tasks))))
         (level (cond ((not context) "dim") ((>= context 75) "error") ((>= context 50) "warning") (else "success")))
         (name (if (equal? model "gpt-6.3-astra") (string-append "gpt-6.3-" (paint "error" "astra")) model)))
    (string-append
      (meter "Context: " context level (detail context count))
      (muted "Model: ") name (spaces (- 15 (string-length model))) (quota "5h: " (numeric short) (numeric short-reset)) "\n"
      (meter "Cache:   " cache "accent" (detail cache hits))
      (muted "Thinking: ") (pad effort 12) (quota "7d: " (numeric long) (numeric long-reset)) "\n"
      (meter "PLAN.md: " plan "accent" (if plan (string-append (share plan) " (" completed "/" total ")") "not-available"))
      (muted (pad "Hooks:" 22)) (muted "Path: ") path "\n"
      (muted "Account: ") (paint "accent" account) (spaces (- 26 (string-length account))) (muted "Process:")
      (if (equal? state "streaming") (paint "warning" " Streaming")
          (if (and context (>= context 80)) (paint "warning" " Consider /handoff") "")))))

;; Older Pank binaries only support a single plain-text line.
(define (render-status model state)
  (string-append "Model: " model "  Account: Codex  Process: " state))

;; Compatibility with the original four-row footer API.
(define (render-footer model state effort path input cached completed total short short-reset long long-reset)
  (render-dashboard model state effort path input cached completed total short short-reset long long-reset "Codex"))
