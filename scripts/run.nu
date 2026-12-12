def --wrapped main [...args: string] {
    $env.REVISION = (^git rev-parse --short HEAD | str trim)
    $env.PANK_PROJECT = $env.PWD
    ^sandbox cargo build --locked
    exec ./target/docker/debug/pank --extensions-dir extensions ...$args
}
