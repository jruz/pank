(define (on-event event detail)
  (if (equal? event "job_complete") detail #f))
