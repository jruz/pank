mod rust '.just/rust.just'
mod gleam '.just/gleam.just'
mod just '.just/just.just'
mod oxfmt '.just/oxfmt.just'
mod git '.just/git.just'
mod tools '.just/tools.just'
mod styleguide '.just/styleguide.just'
mod nushell '.just/nushell.just'
mod worktrees '.just/worktrees.just'

check:
    just just::fmt-check
    just oxfmt::fmt-check
    just gleam::check
    just rust::check

fix:
    just just::fmt-fix
    just oxfmt::fmt-fix
    just gleam::fix
    just rust::fix

setup:
    direnv allow
    just git::hooks-setup

agent-list:
    nu scripts/agent-list.nu

agent-restart PROJECT:
    nu scripts/restart.nu agent {{ quote(PROJECT) }}

[arg('message', long='message')]
[arg('restart', long='restart', value='yes')]
install restart='no' $message='':
    #!/usr/bin/env nu
    if '{{ restart }}' == 'yes' {
        ^nu scripts/restart.nu
    } else if ($env.message | is-not-empty) {
        error make {msg: '--message requires --restart'}
    } else {
        ^just rust::install
    }

test:
    nu --commands '\
        let failed = [test-gleam test-nushell test-lib] \
            | par-each {|suite| try { ^just $suite; null } catch { $suite } } \
            | compact; \
        if ($failed | is-not-empty) { \
            error make {msg: ($failed | str join " ")} \
        }'

test-lib:
    sandbox cargo test --locked --lib

test-rust:
    just rust::test

test-gleam:
    just gleam::test

test-nushell:
    nu scripts/nushell-test.nu scripts

test-core:
    sandbox cargo nextest run --filter-expr 'not binary(ui)'

test-ui:
    just rust::test --test ui

test-e2e:
    sandbox cargo nextest run --filter-expr 'not kind(lib)'
    nu scripts/nushell-test.nu tests
    expect tests/reload.exp

[positional-arguments]
fixture-run *ARGS:
    nu scripts/fixture.nu run "$@"

fixture-clean:
    nu scripts/fixture.nu clean

[positional-arguments]
run *ARGS:
    nu scripts/run.nu "$@"

[positional-arguments]
release +ARGS:
    nu scripts/release.nu "$@"
