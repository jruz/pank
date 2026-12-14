def --wrapped main [...args: string]: nothing -> nothing {
    let revision = (^git rev-parse --short HEAD)
    $env.REVISION = ($revision | str trim)
    $env.PANK_PROJECT = $env.PWD
    ^sandbox cargo build --locked
    exec ./target/docker/debug/pank --extensions-dir extensions ...$args
}
