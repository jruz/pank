use std/assert
use lib/agents.nu

def test-resume-preserves-extension-order []: nothing -> nothing {
    let flags = agents extensions [
        --no-extensions
        --extensions-dir
        'my dir'
        -e
        a
        --extension
        b
        --extension=c
        -ed
        -e=e
        --continue
    ]
    assert equal $flags [
        --no-extensions
        '--extensions-dir=my dir'
        --extension=a
        --extension=b
        --extension=c
        --extension=d
        --extension=e
    ]
}

def test-resume-omits-unrelated-arguments []: nothing -> nothing {
    let flags = agents extensions [--model example --resume old -- -e ignored]
    assert equal (agents resume-command current $flags) '~/.cargo/bin/pank --session-id current'
}

def test-resume-quotes-extension-paths []: nothing -> nothing {
    let flags = agents extensions [-e 'a file; echo $name']
    assert equal (agents resume-command current $flags) "~/.cargo/bin/pank '--extension=a file; echo $name' --session-id current"
    assert error { agents resume-command current ["--extension=can't"] }
}
