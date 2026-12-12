(define conversation-gap 1)
(define activity-gap 1)
(define input-padding 1)
(define panel-margin 0)
(define queue-above #t)

(define (layout)
  (string-append
    (number->string conversation-gap) " "
    (number->string activity-gap) " "
    (number->string input-padding) " "
    (number->string panel-margin) " "
    (if queue-above "above" "below")))
