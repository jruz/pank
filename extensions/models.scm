(define (declared-model provider model)
  (define models (provider-field provider 'models))
  (define declared (assoc model models))
  (unless declared
    (error (string-append "unknown model " provider "/" model ", expected one of: "
                          (string-join (map car models) ", "))))
  declared)

(define (model-context provider model)
  (define window (cadr (declared-model provider model)))
  (and window (number->string window)))

(define (model-levels provider model) (cddr (declared-model provider model)))

(define (validate-thinking provider model level)
  (define levels (model-levels provider model))
  (unless (member level levels)
    (error (string-append "invalid reasoning effort " level " for " provider "/" model
                          ", expected one of: " (string-join levels ", "))))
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
      (define levels (model-levels (car configured) (cadr configured)))
      (define current (if override override (caddr configured)))
      (define remaining (member current levels))
      (list configured (if (and remaining (pair? (cdr remaining))) (cadr remaining) (car levels))))
    (else (error (string-append "Unknown selection action: " action)))))
