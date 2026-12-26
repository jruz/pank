(define completion-commands
  '("/account" "/cache" "/clear" "/clw" "/codex-models" "/context" "/continue"
    "/handoff" "/help" "/instructions" "/job" "/jobs" "/messenger" "/new" "/omit"
    "/preview" "/reference" "/reference-this" "/reload" "/restore" "/resume"
    "/sessions" "/stop-job" "/toggle-tools" "/tools" "/usage" "/woodpecker"))

(define (completion-source token first)
  (define marker (substring token 0 1))
  (cond ((and (equal? first "true") (equal? marker "/")) (string-join completion-commands "\n"))
        ((equal? marker "@") "files")
        (else "")))

(define (completion-menu choices selected)
  (define (row choice)
    (if (equal? choice selected)
        (ui-style "bold" (string-append " › " choice))
        (ui-style "muted" (string-append "   " choice))))
  (cond ((pair? choices) (apply ui-column (map row choices)))
        ((equal? selected "") (ui-style "muted" "   Finding project files…"))
        (else (ui-style "error" selected))))

(define (render-prompt draft)
  (string-append draft "▏"))

(define (render-working state frame) "")

(define (scroll-text messages)
  (cond ((equal? messages "0") "↓ Scrolled up")
        ((equal? messages "1") "↓ 1 new message")
        (else (string-append "↓ " messages " new messages"))))

(define (render-scroll-label messages columns)
  (define text (scroll-text messages))
  (define full (string-append text " · Ctrl+End"))
  (ui-target (if (equal? messages "0") "input.scrolled" "input.scroll-label")
    (if (<= (string-length full) (string->number columns)) full text)))
