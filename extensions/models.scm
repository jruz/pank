(define (model-context provider model)
  (define declared (and (equal? provider "codex") (assoc model codex-context-windows)))
  (and declared (number->string (cdr declared))))

(define fallback-thinking-levels '("none" "minimal" "low" "medium" "high" "xhigh" "max" "ultra" "persistent"))

(define (model-levels provider model)
  (define declared (and (equal? provider "codex") (assoc model codex-thinking-levels)))
  (and declared (cdr declared)))

(define (validate-thinking provider model level)
  (define levels (model-levels provider model))
  (unless (member level (if levels levels fallback-thinking-levels))
    (error (string-append "invalid reasoning effort " level " for " provider "/" model)))
  level)

(define (subagent-models roles)
  (map cadr (filter (lambda (field) field) (map (lambda (role) (assoc 'model role)) roles))))

(define (select-model presets current advance)
  (define remaining (member current presets))
  (cond
    ((not advance) (if remaining current (car presets)))
    ((and remaining (pair? (cdr remaining))) (cadr remaining))
    (else (car presets))))

(define (apply-model-action action presets configured override)
  (cond
    ((equal? action "preset") (list (select-model presets configured #t) #f))
    ((equal? action "thinking")
      (define provider (car configured))
      (define model (cadr configured))
      (define levels (model-levels provider model))
      (unless levels
        (error (string-append "Thinking level cycling unavailable for " provider "/" model)))
      (define current (if override override (caddr configured)))
      (define remaining (member current levels))
      (list configured (if (and remaining (pair? (cdr remaining))) (cadr remaining) (car levels))))
    (else (error (string-append "Unknown selection action: " action)))))
