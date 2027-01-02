use std/assert
use lib/log.nu
use lib/agents.nu

const SCRIPT = path self
const MESSAGE = 'Pank restarted. Verify the running revision and continue the previous task if work remains. Do not repeat the restart.'

def foreground [address: string, deadline: datetime, --exited: int]: nothing -> record {
    mut current = agents terminal $address
    while $current.pid == null or ($exited != null and $current.pid == $exited) or $current.cwd == null or $current.name == null {
        assert ((date now) < $deadline) $'Herdr did not report a foreground process for ($address). Check the terminal before retrying.'
        sleep 100ms
        $current = agents terminal $address
    }
    $current
}

def session-id [pid: int]: nothing -> string {
    let listeners = ^ss --unix --listening --processes --no-header
    let sessions = ($listeners
        | lines
        | where $it =~ $'pid=($pid),'
        | parse --regex '/(?<id>[a-zA-Z0-9-]+)\.sock '
        | get id)
    assert equal ($sessions | length) 1 'Expected one active Pank session socket'
    $sessions | first
}

def identity [file: path]: nothing -> string {
    let info = ^stat --dereference --format=%d:%i $file
    $info | str trim
}

def stop [address: string, target: record]: nothing -> nothing {
    let before = foreground $address ((date now) + 20sec)
    if $before.state == working {
        ^herdr-core wait $address --timeout 120
    }
    let current = foreground $address ((date now) + 20sec)
    assert equal $current.shell $target.shell
    assert equal $current.pid $target.pid
    assert equal (session-id $target.pid) $target.session
    assert ($current.state in [done idle error]) 'Pank is still busy'
    interrupt $address $target
}

def interrupt [address: string, target: record]: nothing -> nothing {
    ^herdr-core keys $address ctrl+c ctrl+c
    ^timeout 20 tail $'--pid=($target.pid)' --follow /dev/null
    let shell = foreground $address ((date now) + 20sec) --exited $target.pid
    assert equal $shell.shell $target.shell 'The terminal shell changed during restart'
    assert equal $shell.pid $target.shell 'Another process has the foreground; launch cancelled'
    assert equal $shell.cwd $target.cwd 'The shell changed directory; launch cancelled'
}

def ready [current: record, target: record]: nothing -> bool {
    assert equal $current.shell $target.shell 'The terminal shell changed during restart'
    if $current.pid == $target.shell { return false }
    assert equal $current.name pank 'Another process has the foreground; restart cancelled'
    assert equal $current.cwd $target.cwd
    $current.app == pank and $current.state == idle
}

def wait-for-idle [address: string, target: record]: nothing -> record {
    let deadline = (date now) + 20sec
    let events = job spawn {
        for event in (^herdr-core events --terminal $address | lines) {
            true | job send 0
        }
    }
    mut current = foreground $address $deadline
    while not (ready $current $target) {
        let remaining = $deadline - (date now)
        assert ($remaining > 0sec) $'Pank did not become idle in ($address) within 20 seconds'
        job recv --timeout $remaining
        $current = foreground $address $deadline
    }
    job kill $events
    $current
}

def verify [address: string, target: record]: nothing -> nothing {
    let started = wait-for-idle $address $target
    let pid = $started.pid
    assert equal (identity $'/proc/($pid)/exe') $target.binary
    assert equal (session-id $pid) $target.session
    log ok $'Verified Pank process ($pid) in session ($target.session)'
}

def "main resume" [
    address: string # Herdr terminal address
    snapshot: string # JSON snapshot of the session and installed binary
]: nothing -> nothing {
    let target = $snapshot | from json
    stop $address $target
    ^herdr-core send $address $target.command
    verify $address $target
    let sent = ^herdr-core send $address --if idle -- $target.message
    assert ($sent | from json | get started) 'Herdr did not start a continuation turn'
}

def restart-target [address: string]: nothing -> record {
    let current = foreground $address ((date now) + 20sec)
    assert equal $current.name pank 'Run just install --restart from Pank in Herdr'
    assert ($current.shell != $current.pid) 'Pank must run inside a shell to restart'
    let pid = $current.pid
    let session = session-id $pid
    let args = open --raw $'/proc/($pid)/cmdline' | decode utf-8 | split row (char nul)
    {
        pid: $pid
        shell: $current.shell
        cwd: $current.cwd
        session: $session
        command: (agents resume-command $session (agents extensions ($args | skip 1)))
    }
}

def "main agent" [
    project: string # PID, absolute directory or project name
]: nothing -> nothing {
    let matches = agents select-target $project
    assert ($matches | is-not-empty) 'No local Pank found; check just agent-list'
    assert equal ($matches | length) 1 'Multiple Pank agents match; specify a PID or unique project path'
    let target = $matches | first
    assert ($target.status in [done idle error]) $"Cannot restart Pank ($target.pid): ($target.status)"
    let address = $target.address
    let binary = identity ($env.HOME | path join .cargo bin pank)
    assert (agents installed $target.pid) 'Pank executable changed'
    assert equal (agents cwd $target.pid) $target.cwd
    let current = foreground $address ((date now) + 20sec)
    assert equal $current.shell $target.shell
    let status = agents status $target $current
    assert ($status in [done idle error]) $"Cannot restart Pank ($target.pid): ($status)"
    let snapshot = restart-target $address
    assert equal $snapshot.pid $target.pid
    assert equal $snapshot.shell $target.shell
    interrupt $address $target
    ^env --unset=HC_TERMINAL_ID herdr-core send $address $snapshot.command
    verify $address ($snapshot | insert binary $binary)
}

def main []: nothing -> nothing {
    let message = $env.message
    let address = $env.HC_TERMINAL_ID
    let original = restart-target $address
    let revision = ^git rev-parse --short HEAD
    $env.REVISION = ($revision | str trim)
    ^just rust::install
    let binary = identity ($env.HOME | path join .cargo bin pank)
    let continuation = if ($message | is-empty) { $MESSAGE } else { $message }
    let target = $original | merge {binary: $binary, message: $continuation}
    (^systemd-run --user --collect --same-dir --expand-environment=no
        --property=RuntimeMaxSec=180 --setenv=PATH
        $'--unit=pank-restart-($target.pid)'
        $nu.current-exe $SCRIPT resume $address ($target | to json --raw))
    log info $'Restart scheduled for session ($target.session) after this reply'
}
