;; First nonblank file wins in each scope. Global roots are resolved by Pank.
(define (instruction-order)
  "global:pank,home-pank,codex\nproject:.pank,.codex,.")
