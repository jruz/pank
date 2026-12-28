(define (meter label value color)
  (define pct (max 0 (min 100 value)))
  (define filled (exact (ceiling (/ pct 10))))
  (string-append "  [[status.label]]" label ": [[" color "]]" (make-string filled #\━)
    "[[status.label]]" (make-string (- 10 filled) #\─) "[[status.value]] "
    (number->string (exact (round pct))) "%"))

(define (context-meter usage model)
  (define context-budget (ui-field model "context"))
  (define input (ui-field usage "input"))
  (if (and input context-budget)
      (let ((pct (/ (* 100 (string->number input)) (string->number context-budget))))
        (meter "Context" pct (cond ((>= pct 75) "status.error") ((>= pct 50) "status.warning") (else "status.meter"))))
      ""))

(define (cache-miss usage)
  (if (ui-field usage "missed") "  [[status.label]]Cache:[[status.value]] [[status.error]]MISS[[status.value]]" ""))

(define (quota-meter limits key label)
  (define window (ui-field limits key))
  (define used (and window (ui-field window "used")))
  (if used
      (let ((left (- 100 (string->number used))))
        (meter label left (cond ((< left 20) "status.error") ((<= left 40) "status.warning") (else "status.meter"))))
      ""))

(define (unread-messages facts)
  (define status (ui-field (ui-field facts "extensions") "messenger"))
  (define unread (and status (ui-field status "unread")))
  (if (and unread (not (equal? unread "0")))
      (string-append "  [[status.warning]]Messages: " unread " unread[[status.value]]")
      ""))

(define (watched-pipelines facts)
  (define status (ui-field (ui-field facts "extensions") "woodpecker"))
  (define watches (if status (ui-field status "watches") '()))
  (define retrying (filter (lambda (watch) (ui-field watch "problem")) watches))
  (cond ((null? watches) "")
        ((pair? retrying) "  [[status.error]]CI: retrying[[status.value]]")
        (else (string-append "  [[status.label]]CI:[[status.value]] " (number->string (length watches)) " watched"))))

(define (selected-account facts)
  (define selected (ui-field (ui-field facts "extensions") "account"))
  (if (and selected (equal? (ui-field selected "provider") (ui-field facts "provider")))
      (string-append "  [[status.label]]Account:[[status.value]] " (ui-field facts "account"))
      ""))

(define (active-agents facts)
  (define active (ui-field (ui-field facts "workers") "active"))
  (if (equal? active "0") "" (string-append "  [[status.label]]Agents:[[status.value]] " active)))

(define (fast-effort effort)
  (define size (string-length effort))
  (define colors
    (cond ((= size 5) '("#facc15" "#fdad00" "#fe8c00" "#fc661b" "#ef4444"))
          ((= size 6) '("#facc15" "#fdb300" "#fe9a00" "#fe7d00" "#fa5f26" "#ef4444"))
          (else '("#facc15" "#fcc500" "#fcbe00" "#fdb700" "#fdb000" "#fda900"
                  "#fea200" "#fe9b00" "#fe9400" "#fe8c00" "#fe8400" "#fe7b00"
                  "#ff7200" "#fe6a13" "#fb6221" "#f95b2c" "#f65335" "#f34c3d" "#ef4444"))))
  (define (letter index)
    (define position (/ (* index (- (length colors) 1)) (max 1 (- size 1))))
    (string-append "[[" (list-ref colors (exact (round position))) "]]" (substring effort index (+ index 1))))
  (apply string-append (map letter (range 0 size))))

(define (status-effort model)
  (define effort (ui-field model "effort"))
  (define modes (ui-field model "modes"))
  (cond ((and modes (member "fast" modes)) (fast-effort effort))
        ((equal? effort "persistent") (string-append "[[#a855f7]]" effort))
        (else effort)))

(define (hook-status facts)
  (define hook (ui-field facts "hook-status"))
  (define state (and hook (ui-field hook "state")))
  (if hook
      (string-append "  [[status.label]]Hooks: [[status.value]]" (ui-field hook "name") " "
        (cond ((equal? state "pending") "[[status.warning]]●")
              ((equal? state "failure") "[[status.error]]✗")
              (else "[[status.meter]]✓"))
        "[[status.value]]")
      ""))

(define (render-statusline)
  (define facts (ui-snapshot))
  (define model (ui-field facts "model"))
  (define limits (ui-field facts "limits"))
  (string-append "[[status.value]]" (ui-field facts "provider") "/"
    (ui-field model "name") ":" (status-effort model) "[[status.value]]"
    (hook-status facts)
    (context-meter (ui-field facts "usage") model)
    (quota-meter limits "short" "5h")
    (quota-meter limits "long" "7d")
    (cache-miss (ui-field facts "usage"))
    (active-agents facts)
    (selected-account facts)
    (unread-messages facts)
    (watched-pipelines facts)))
