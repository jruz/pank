set working-directory := '../extensions'

check:
    just gleam::fmt-check
    sandbox gleam build --warnings-as-errors

fix:
    just gleam::fmt-fix

fmt-check:
    sandbox gleam format --check src test

fmt-fix:
    sandbox gleam format src test

test:
    sandbox gleam test
