(define conversation-gap 1)
(define input-padding 1)
(define panel-margin 0)
(define messages-rows 10)

(define (layout)
  (string-append
    (number->string conversation-gap) " "
    (number->string input-padding) " "
    (number->string panel-margin)))

(define (layout-blocks)
  (list
    (list "conversation" "fill" 0 #t)
    (list "messages" messages-rows 1 #t)
    (list "activityline" "auto" 1 #t)
    (list "input" "auto" 0 #t)
    (list "statusline" "auto" 0 #t)))
