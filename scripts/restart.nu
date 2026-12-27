use std/assert
use lib/log.nu
use lib/agents.nu

const SCRIPT = path self
const MESSAGE = 'Pank restarted. Verify the running revision and continue the previous task if work remains. Do not repeat the restart.'

def terminal [address: string]: nothing -> record {
    let raw = ^herdr-core get $address
    $raw | from json | select pid foreground status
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
    if (terminal $address).status.state == working {
        let result = ^herdr-core wait $address --timeout 120
    }
    let current = terminal $address
    assert equal $current.foreground.pid $target.pid
    assert equal (session-id $target.pid) $target.session
    assert ($current.status.state in [done idle]) 'Pank is still busy'
    interrupt $address $target.pid
}

def interrupt [address: string, pid: int]: nothing -> nothing {
    let keys = ^herdr-core keys $address ctrl+c ctrl+c
    ^timeout 20 tail $'--pid=($pid)' --follow /dev/null
}

def resume [address: string, target: record]: nothing -> nothing {
    let shell = terminal $address
    assert equal $shell.foreground.pid $target.shell
    assert equal $shell.foreground.cwd $target.cwd
    let sent = ^herdr-core send $address $'~/.cargo/bin/pank --resume ($target.session)'
}

def wait-for-idle [address: string]: nothing -> nothing {
    let events = job spawn {
        for event in (^herdr-core events --terminal $address | lines) {
            true | job send 0
        }
    }
    loop {
        let event = job recv --timeout 20sec
        let current = terminal $address
        if $current.status.app? == pank and $current.status.state? == idle {
            job kill $events
            return
        }
    }
}

def verify [address: string, target: record]: nothing -> nothing {
    wait-for-idle $address
    let pid = (terminal $address).foreground.pid
    assert equal (identity $'/proc/($pid)/exe') $target.binary
    assert equal (session-id $pid) $target.session
    log ok $'Verified Pank process ($pid) in session ($target.session)'
}

def "main resume" [address: string, snapshot: string]: nothing -> nothing {
    let target = $snapshot | from json
    stop $address $target
    resume $address $target
    verify $address $target
    let sent = ^herdr-core send $address --if idle $MESSAGE
    assert ($sent | from json | get started) 'Herdr did not start a continuation turn'
}

def restart-target [address: string]: nothing -> record {
    let current = terminal $address
    assert equal $current.foreground.name pank 'Run just install --restart from Pank in Herdr'
    let pid = $current.foreground.pid
    {
        pid: $pid
        shell: $current.pid
        cwd: $current.foreground.cwd
        session: (session-id $pid)
    }
}

def "main agent" [project: string]: nothing -> nothing {
    let matches = agents select-target $project
    assert ($matches | is-not-empty) 'No local Pank found; check just agent-list'
    assert equal ($matches | length) 1 'Multiple Pank agents match; specify a PID or unique project path'
    let target = $matches | first
    assert ($target.status in [done idle]) $"Cannot restart Pank ($target.pid): ($target.status)"
    let address = $target.address
    let binary = identity ($env.HOME | path join .cargo bin pank)
    assert (agents installed $target.pid) 'Pank executable changed'
    assert equal (agents cwd $target.pid) $target.cwd
    let current = agents terminal $address
    assert equal $current.shell $target.shell
    let status = agents status $target $current
    assert ($status in [done idle]) $"Cannot restart Pank ($target.pid): ($status)"
    interrupt $address $target.pid
    let shell = terminal $address
    assert equal $shell.foreground.pid $target.shell
    assert equal $shell.foreground.cwd $target.cwd
    let sent = ^env --unset=HC_TERMINAL_ID herdr-core send $address '~/.cargo/bin/pank --continue'
    wait-for-idle $address
    let started = agents terminal $address
    assert equal $started.cwd $target.cwd
    assert equal (identity $'/proc/($started.pid)/exe') $binary
    log ok $'Restarted Pank ($started.pid) in ($started.cwd)'
}

def main []: nothing -> nothing {
    let address = $env.HC_TERMINAL_ID
    let original = restart-target $address
    let revision = ^git rev-parse --short HEAD
    $env.REVISION = ($revision | str trim)
    ^just rust::install
    let binary = identity ($env.HOME | path join .cargo bin pank)
    let target = $original | insert binary $binary
    (^systemd-run --user --collect --same-dir
        --property=RuntimeMaxSec=180 --setenv=PATH
        $'--unit=pank-restart-($target.pid)'
        $nu.current-exe $SCRIPT resume $address ($target | to json --raw))
    log info $'Restart scheduled for session ($target.session) after this reply'
}
