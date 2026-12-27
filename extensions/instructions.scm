;; First nonblank file wins in each scope. Global roots are resolved by Pank.
(define (instruction-order)
  "global:pank,home-pank,codex\nproject:.pank,.codex,.")

(define (skill-instructions raw exclusions)
  (define excluded (map json-text (json-items exclusions)))
  (define (text row key) (json-text (json-at row key)))
  (define (render row)
    (define path (json-at row "/path"))
    (define body (json-at row "/text"))
    (define prompt
      (string-append "Skill: " (text row "/name") " — " (text row "/description")
        "\nPath: " (json-text path)
        "\nResolve relative references from: " (text row "/directory")
        (if (equal? body "null") "\nRead the skill when relevant." (string-append "\n" (json-text body)))))
    (string-append "[" path "," (json-string prompt) "]"))
  (define (select rows seen result)
    (if (null? rows) result
        (let* ((row (car rows)) (name (text row "/name")))
          (if (member name seen)
              (select (cdr rows) seen result)
              (select (cdr rows) (cons name seen) (cons (render row) result))))))
  (string-append "[" (string-join (select (reverse (json-items raw)) excluded '()) ",") "]"))
