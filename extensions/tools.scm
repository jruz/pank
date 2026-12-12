;; Called before each native tool. Return #f to delegate, or a string to
;; replace the result without running the native tool. Arguments are JSON.
(define (handle-tool name arguments) #f)
