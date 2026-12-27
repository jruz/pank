use lib/agents.nu

def main []: nothing -> string {
    (agents list
        | each {|process|
            let pid = $process.pid
            let exe = $"/proc/($pid)/exe"
            let output = ^$exe --version
            let build = ($output
                | lines
                | parse '{key}: {value}'
                | transpose --header-row --as-record)
            {
                pid: $pid
                version: $build.version
                revision: $build.revision
                status: $process.status
                cwd: $process.cwd
            }
        }
        | to tsv)
}
