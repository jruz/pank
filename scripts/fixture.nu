use lib/log.nu

const root = 'tmp/fixtures/agy'
const socket = 'tmp/fixtures/agy/tmux.sock'

def main []: nothing -> nothing {
    help main | print
}

def 'main run' [--installed --resume --headless]: nothing -> nothing {
    let binary = if $installed {
        $env.HOME | path join .cargo bin pank
    } else {
        $env.PWD | path join target dist pank-unknown-linux-musl-x86_64
    }
    let fixture = ($env.PWD | path join tests fixtures agy)
    ^test -x ($fixture | path join agy)
    ^test -x $binary
    let home = ($env.PWD | path join $root home)
    mkdir $home
    let python = (which python3 | first | get path | path dirname)
    let args = [
        -i $"HOME=($home)" $"PANK_CONFIG_DIR=($home)/pank"
        $"PATH=($fixture):($python)" TERM=xterm-256color LANG=C.UTF-8
        $binary --model agy/gemini-4-neon:high --extensions-dir $home --no-config
        ...(if $resume { ['-c'] } else { [] })
    ]
    if $headless {
        ^env ...$args --tools read,codemode -p fixture
        return
    }
    ^tmux -S $socket -f /dev/null new-session -d -s fixture -x 110 -y 35 env ...$args
    print $"tmux -S ($socket) attach -t fixture"
}

def 'main clean' []: nothing -> nothing {
    if ($socket | path exists) {
        let stop = (^tmux -S $socket kill-session -t '=fixture' | complete)
        if $stop.exit_code != 0 and not ($stop.stderr | str starts-with 'no server running on ') {
            log error $stop.stderr
            exit 1
        }
    }
    rm --recursive --force $root
}
