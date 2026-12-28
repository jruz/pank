use lib/agents.nu

def main []: nothing -> string {
    mut rows = []
    for process in (agents list) {
        let pid = $process.pid
        let exe = $"/proc/($pid)/exe"
        let output = ^$exe --version
        let build = ($output
            | lines
            | parse '{key}: {value}'
            | transpose --header-row --as-record)
        $rows ++= [{
            pid: $pid
            version: $build.version
            revision: $build.revision
            status: $process.status
            cwd: $process.cwd
        }]
    }
    $rows | to tsv
}
