(define (base-workflow command)
  (cond
    ((equal? command "new") "reset")
    ((equal? command "sessions") "list")
    ((equal? command "resume") "resume")
    (else "notice Unknown session workflow. Session unchanged.")))
(define (session-workflow command pending facts empty) (base-workflow command))
