;; Synthetic cards only. No project data, requests to CI, or shell calls.
(define (render-preview state)
  (let ((detail
         (cond
           ((equal? state "pending") "Pending · waiting for a runner")
           ((equal? state "running") "Running · step 2/4: tests")
           ((equal? state "failure") "Failed · tests exited 1\n  example.rs:42: expected 3, found 4")
           ((equal? state "monitoring-error") "Monitoring unavailable · last known state: running")
           (else #f))))
    (if detail
        (string-append "Sample pipeline · owner/repo #42 · main @ a1b2c3d\n  " detail)
        #f)))
