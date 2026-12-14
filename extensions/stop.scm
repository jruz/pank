(define (on-stop tokens)
  (if (> (string->number tokens) 200000)
      (string-append
       "Previous turn stopped at " tokens " input tokens. "
       "Aim for 200k and stay below 300k. Preserve the full transcript.")
      #f))
