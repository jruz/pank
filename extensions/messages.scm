(define (message-rows color content)
  (if (equal? content "") ""
    (apply string-append
      (map (lambda (line) (string-append color " " line "\n"))
        (ui-split content "\n")))))

(define (render-messages feedback hints errors)
  (string-append
    (message-rows "yellow" hints)
    (message-rows "red" errors)
    (message-rows "yellow" feedback)))
