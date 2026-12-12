(define (tool-view mode)
  (if (equal? mode "compact")
    "summary paths commands source"
    "summary paths commands source arguments result gap"))
