use std/assert

export def extensions [args: list<string>]: nothing -> list<string> {
    mut flags = []
    mut pending = ''
    for arg in $args {
        if $pending != '' {
            $flags ++= [$'($pending)=($arg)']
            $pending = ''
            continue
        }
        match $arg {
            '--' => { break }
            '-e' | '--extension' => { $pending = '--extension' }
            '--extensions-dir' => { $pending = $arg }
            '--no-extensions' => { $flags ++= [$arg] }
            _ if $arg =~ '^--(extension|extensions-dir)=' => { $flags ++= [$arg] }
            _ if $arg =~ '^-e.' => { $flags ++= [($arg | str replace --regex '^-e=?' '--extension=')] }
        }
    }
    $flags
}

export def resume-command [session: string, flags: list<string>]: nothing -> string {
    let quoted = $flags | each {|flag|
        assert ($flag !~ "['[:cntrl:]]") 'Unsafe characters in extension path'
        $"'($flag)'"
    }
    ['~/.cargo/bin/pank' ...$quoted '--session-id' $session] | str join ' '
}

export def installed [pid: int]: nothing -> bool {
    let binary = $env.HOME | path join .cargo bin pank
    let exe = ^readlink --no-newline $"/proc/($pid)/exe"
    $exe in [$binary ($binary + ' (deleted)')]
}

export def cwd [pid: int]: nothing -> string {
    ^readlink --no-newline $"/proc/($pid)/cwd"
}

def processes []: nothing -> list {
    let uid = ^id --user
    let rows = ^ps --user ($uid | str trim) --no-headers --format pid,comm
    ($rows
        | lines
        | parse --regex '^\s*(?<pid>\d+) pank$'
        | update pid { into int }
        | where (installed $it.pid)
        | insert cwd {|p| cwd $p.pid }
        | sort-by cwd pid)
}

export def terminal [address: string]: nothing -> record {
    let raw = ^herdr-core get $address
    let t = $raw | from json
    {
        address: $address
        shell: $t.pid
        pid: $t.foreground?.pid?
        name: $t.foreground?.name?
        cwd: $t.foreground?.cwd?
        app: $t.status?.app?
        state: $t.status?.state?
    }
}

export def status [process: record, term: record]: nothing -> string {
    if $term.address == $env.HC_TERMINAL_ID? { return 'self' }
    if $term.pid != $process.pid or $term.cwd != $process.cwd { return 'changed' }
    if $term.name != 'pank' or $term.app != 'pank' { return 'unmanaged' }
    if $term.shell == null or $term.shell == $term.pid { return 'no-shell' }
    match $term.state {
        'done' | 'idle' | 'error' => $term.state
        _ => 'busy'
    }
}

def agent-terminals []: nothing -> list {
    let raw = ^herdr-core ls
    let agents = ($raw
        | from json
        | get terminals
        | where agent == pank and address !~ '/')
    mut terminals = []
    for agent in $agents {
        $terminals ++= [(terminal $agent.address)]
    }
    $terminals
}

export def list []: nothing -> list {
    let local = processes
    let terminals = agent-terminals
    ($local | each {|p|
        let matches = $terminals | where pid == $p.pid
        match ($matches | length) {
            0 => ($p | insert status unmanaged)
            1 => {
                let term = $matches | first
                $p | merge {address: $term.address, shell: $term.shell, status: (status $p $term)}
            }
            _ => ($p | insert status ambiguous)
        }
    })
}

export def select-target [selector: string]: nothing -> list {
    if ($selector | is-empty) { return [] }
    let agents = list
    if $selector =~ '^\d+$' {
        return ($agents | where ($it.pid | into string) == $selector)
    }
    if ($selector | str starts-with '/') {
        return ($agents | where cwd == $selector)
    }
    $agents | where ($it.cwd | str ends-with $"/($selector)")
}
