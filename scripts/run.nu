def --wrapped main [...args: string]: nothing -> nothing {
    let revision = (^git rev-parse --short HEAD)
    $env.REVISION = ($revision | str trim)
    $env.PANK_PROJECT = $env.PWD
    ^sandbox cargo build --locked
    if ('PANK_EXTENSIONS_DIR' not-in $env) { $env.PANK_EXTENSIONS_DIR = ($env.PWD | path join extensions) }
    exec ./target/docker/debug/pank ...$args
}
