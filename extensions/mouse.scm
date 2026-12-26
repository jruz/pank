(define scroll-lines 1)

(define (on-mouse kind button control alt shift mode column row target)
  (let ((chat (and (equal? mode "chat") (equal? shift "false")))
        (left (equal? button "left")))
    (cond
      ((equal? kind "release") (if (and chat left) "copy" "cancel"))
      ((not (and chat left)) "ignore")
      ((and (equal? kind "press") (equal? target "scroll-label")) "bottom")
      ((equal? kind "press") "start")
      ((equal? kind "drag") "extend")
      (else "ignore"))))
