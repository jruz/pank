(define (on-stop tokens)
  (if (> (string->number tokens) 200000)
      (string-append
       "Previous turn stopped at " tokens " input tokens. "
       "Aim for 200k and stay below 300k. Check usage_status and use select_turn "
       "to omit only completed turns that are no longer relevant. Preserve the full transcript.")
      #f))
