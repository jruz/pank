def --wrapped main [...args: string] {
    let state = ($env.HOME | path join .config pank)
    let binary = ($env.PWD | path join target docker debug pank)
    if (^git rev-list --all --max-count=1 | is-empty) {
        $env.REVISION = "uncommitted"
    }
    ^sandbox cargo build --locked
    (exec sandbox
        --mount $"type=bind,src=($binary),dst=/usr/local/bin/cargo-pank,readonly"
        --mount $"type=bind,src=($state),dst=($state)"
        --env $"PANK_PROJECT=($env.PWD)"
        -- cargo-pank ...$args)
}
