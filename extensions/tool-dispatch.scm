(define (invoke-session-tool name args entries)
  (or (session-tool name args entries)
      (let ((text (handle-tool name args)))
        (and text (tool-response text "null" "success" "[]")))))
