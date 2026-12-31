use std/assert

def run-checker [root: path]: nothing -> record<exit_code: int, stdout: string, stderr: string> {
    const CHECKER = path self architecture-check.nu
    cd $root
    ^$nu.current-exe $CHECKER src crates/gleam/src extensions/src | complete
}

def check-tree [source: path, files: list<record<path: string, content: string>>]: nothing -> record<exit_code: int, stdout: string, stderr: string> {
    let root = (mktemp --directory | path expand)
    for directory in [src crates/gleam/src extensions/src] {
        mkdir ($root | path join $directory)
    }
    for file in $files {
        let destination = ($root | path join $source $file.path)
        mkdir ($destination | path dirname)
        $file.content | save $destination
    }
    let result = (run-checker $root)
    rm --recursive $root
    $result | update stdout { ansi strip } | update stderr { ansi strip }
}

def check-fixture [files: list<record<path: string, content: string>>]: nothing -> record<exit_code: int, stdout: string, stderr: string> {
    check-tree src $files
}

def assert-clean []: record<exit_code: int, stdout: string, stderr: string> -> nothing {
    let result = $in
    assert equal $result.exit_code 0
    assert equal $result.stdout ''
    assert equal ($result.stderr | str trim) '[OK] layers only call the layers they depend on'
}

def assert-violations [result: record<exit_code: int, stdout: string, stderr: string>, expected: list<string>]: nothing -> nothing {
    assert equal $result.exit_code 1
    assert equal $result.stdout ''
    assert equal ($result.stderr | lines | sort) ($expected | each {|message| $"[ERROR] ($message)" } | sort)
}

def test-clean-project []: nothing -> nothing {
    check-fixture [
        {path: main.rs, content: 'commands::run(); utils::log();'}
        {path: commands/run.rs, content: 'crate::core::sync(); crate::utils::log();'}
        {
            path: core/sync.rs
            content: 'crate::libs::git(); crate::utils::log(); crate::core::report();'
        }
        {path: libs/git.rs, content: 'crate::utils::log();'}
        {
            path: utils/log.rs
            content: 'external::core::sync(); crate::unknown::helper();'
        }
    ] | assert-clean
}

def test-no-matching-references []: nothing -> nothing {
    check-fixture [
        {path: main.rs, content: 'fn main() {}'}
        {path: commands/run.rs, content: 'fn run() {}'}
        {path: core/sync.rs, content: 'use std::path::Path;'}
        {path: libs/git.rs, content: 'external::commands::run();'}
        {path: utils/log.rs, content: 'crate::unknown::helper();'}
    ] | assert-clean
}

def test-multiple-references-on-one-line []: nothing -> nothing {
    let result = (check-fixture [
        {path: commands/run.rs, content: 'crate::core::sync(); crate::libs::git();'}
    ])
    assert-violations $result ['src/commands/run.rs:1: commands cannot call libs::git']
}

def test-line-numbers-after-blank-and-nonmatching-lines []: nothing -> nothing {
    let result = (check-fixture [
        {path: commands/run.rs, content: "\nfn run() {}\n\ncrate::libs::git();\n"}
        {path: main.rs, content: "\nfn main() {}\n\ncore::sync();\n"}
    ])
    assert-violations $result [
        'src/commands/run.rs:4: commands cannot call libs::git'
        'src/main.rs:4: main cannot call core'
    ]
}

def test-nested-same-owner-modules []: nothing -> nothing {
    check-fixture [
        {path: commands/run/nested.rs, content: 'crate::commands::run::helper();'}
        {path: core/sync/nested.rs, content: 'crate::core::sync::helper();'}
        {path: libs/git/nested.rs, content: 'crate::libs::git::helper();'}
        {path: utils/log/nested.rs, content: 'crate::utils::log::helper();'}
    ] | assert-clean
}

def test-forbidden-same-layer-siblings []: nothing -> nothing {
    let result = (check-fixture [
        {path: commands/run.rs, content: 'crate::commands::other();'}
        {path: libs/git/nested.rs, content: 'crate::libs::other();'}
        {path: utils/log.rs, content: 'crate::utils::other();'}
    ])
    assert-violations $result [
        'src/commands/run.rs:1: commands cannot call commands::other'
        'src/libs/git/nested.rs:1: libs cannot call libs::other'
        'src/utils/log.rs:1: utils cannot call utils::other'
    ]
}

def test-forbidden-known-cross-layer-references []: nothing -> nothing {
    let result = (check-fixture [
        {path: commands/run.rs, content: 'crate::libs::git();'}
        {path: core/sync.rs, content: 'crate::commands::run();'}
        {path: libs/git.rs, content: 'crate::commands::run(); crate::core::sync();'}
        {
            path: utils/log.rs
            content: 'crate::commands::run(); crate::core::sync(); crate::libs::git();'
        }
    ])
    assert-violations $result [
        'src/commands/run.rs:1: commands cannot call libs::git'
        'src/core/sync.rs:1: core cannot call commands::run'
        'src/libs/git.rs:1: libs cannot call commands::run'
        'src/libs/git.rs:1: libs cannot call core::sync'
        'src/utils/log.rs:1: utils cannot call commands::run'
        'src/utils/log.rs:1: utils cannot call core::sync'
        'src/utils/log.rs:1: utils cannot call libs::git'
        'src: dependency cycle: commands/run -> libs/git -> commands/run'
    ]
}

def test-main-forbidden-core-and-libs []: nothing -> nothing {
    let result = (check-fixture [
        {
            path: main.rs
            content: 'commands::run(); core::sync(); libs::git(); utils::log();'
        }
    ])
    assert-violations $result [
        'src/main.rs:1: main cannot call core'
        'src/main.rs:1: main cannot call libs'
    ]
}

def test-missing-optional-layers-and-entrypoint []: nothing -> nothing {
    check-fixture [
        {path: core/sync.rs, content: 'crate::libs::git(); crate::utils::log();'}
    ] | assert-clean
}

def test-dependency-cycle []: nothing -> nothing {
    let result = (check-fixture [
        {path: chat.rs, content: 'use crate::{jobs::{self, Registry}, provider};'}
        {path: jobs.rs, content: 'use crate::workers::pool;'}
        {path: provider.rs, content: 'fn preset() {}'}
        {path: workers/mod.rs, content: 'mod model; mod pool;'}
        {path: workers/model.rs, content: 'fn start() { crate::chat::send(); }'}
        {path: workers/pool.rs, content: 'use super::model;'}
    ])
    assert-violations $result [
        'src: dependency cycle: chat -> jobs -> workers/pool -> workers/model -> chat'
    ]
}

def test-runtime-cycle []: nothing -> nothing {
    let result = (check-tree crates/gleam/src [
        {path: worker.rs, content: 'use crate::request;'}
        {path: request.rs, content: 'use crate::worker;'}
    ])
    assert-violations $result ['crates/gleam/src: dependency cycle: request -> worker -> request']
}

def test-extension-cycle []: nothing -> nothing {
    let result = (check-tree extensions/src [
        {path: chat.gleam, content: 'import ui/editor as e'}
        {path: ui/editor.gleam, content: 'import chat.{type Message}'}
    ])
    assert-violations $result ['extensions/src: dependency cycle: chat -> ui/editor -> chat']
}

def test-shared-dependency []: nothing -> nothing {
    check-fixture [
        {path: chat.rs, content: 'use crate::{jobs, provider};'}
        {path: jobs.rs, content: 'use crate::provider;'}
        {path: provider.rs, content: '// crate::chat is the caller'}
    ] | assert-clean
}

def test-empty-source-tree []: nothing -> nothing {
    check-fixture [] | assert-clean
}
