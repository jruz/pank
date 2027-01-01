use std/assert

def register [port: int] {
    let route = {name: pank, host: minisforum, port: $port}
    let result = (http post --full --content-type application/json https://apps-route.jruz.mini/ $route)
    assert equal $result.status 204
    let url = 'https://pank.jruz.mini/'
    for attempt in 1..16 {
        let response = (http get --full --allow-errors --max-time 3sec $url)
        if $response.status == 200 {
            assert ($response.body | str contains 'Pank · Styleguide') 'Unexpected preview page'
            print $url
            return
        }
        if $response.status not-in [502 503 504] or $attempt == 16 {
            assert equal $response.status 200 $"Check the apps-route upstream for ($url)"
        }
        sleep 500ms
    }
}

def main []: nothing -> nothing {
    let catalog = (^sandbox cargo run --locked --package pank-gleam --example styleguide)
    $catalog | save --force tmp/scenarios.json
    let ip = (^tailscale ip -4 | str trim)
    assert ($ip | is-not-empty) 'Missing Tailnet IPv4 address'
    let port = (port)
    $env.SANDBOX_OWNER_PID = ($nu.pid | into string)
    let container = (^sandbox --detach
        --publish $"($ip):($port):4321"
        --publish $"127.0.0.1:($port):4321"
        -- bun styleguide/server.js | str trim)
    try {
        register $port
        let status = ^docker wait $container
        assert equal ($status | str trim | into int) 0 'Styleguide server exited unexpectedly'
    } finally {
        ^docker stop --timeout 1 $container
    }
}
