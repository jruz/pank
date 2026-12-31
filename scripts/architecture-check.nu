use std/assert
use lib/log.nu

const LAYERS = {
    commands: {calls: [core utils], siblings: false}
    core: {calls: [libs utils], siblings: true}
    libs: {calls: [utils], siblings: false}
    utils: {calls: [], siblings: false}
}

const ENTRYPOINT_CALLS = [commands utils]

def file-calls [pattern: string]: path -> table {
    let file = ($in | path expand)
    let relative = ($file | path relative-to $env.PWD)
    (open $file
        | lines
        | enumerate
        | find --regex $pattern --columns [item] --no-highlight
        | each {|row|
            $row.item
                | parse --regex $pattern
                | insert file $relative
                | insert line ($row.index + 1)
        }
        | flatten)
}

def owner [layer_root: path]: path -> string {
    path relative-to $layer_root | path split | first | str replace --regex '\.rs$' ''
}

def is-allowed [layer: record, module: string]: record -> bool {
    let call = $in
    if $LAYERS not-has $call.target {
        return true
    }
    if $call.target == $layer.name {
        return ($layer.rule.siblings or $call.module == $module)
    }
    $call.target in $layer.rule.calls
}

def layer-violations []: record -> list<string> {
    let layer = $in
    (glob ($layer.root | path join '**/*.rs')
        | each {|file|
            let module = ($file | owner $layer.root)
            ($file
                | file-calls 'crate::(?<target>\w+)::(?<module>\w+)'
                | where not ($it | is-allowed $layer $module))
        }
        | flatten
        | each {|call| $"($call.file):($call.line): ($layer.name) cannot call ($call.target)::($call.module)" })
}

def entrypoint-violations [entrypoint: path]: nothing -> list<string> {
    if not ($entrypoint | path exists) {
        return []
    }
    ($entrypoint
        | file-calls '\b(?<target>commands|core|libs|utils)::'
        | where target not-in $ENTRYPOINT_CALLS
        | each {|call| $"($call.file):($call.line): main cannot call ($call.target)" })
}

def module-name [source: path]: path -> string {
    path relative-to $source | str replace --regex '(/mod)?\.rs$' ''
}

def split-group []: string -> list<string> {
    mut depth = 0
    mut current = ''
    mut items = []
    for char in ($in | split chars) {
        if $char == ',' and $depth == 0 {
            $items ++= [$current]
            $current = ''
            continue
        }
        $depth += (match $char { '{' => 1, '}' => -1, _ => 0 })
        $current += $char
    }
    $items | append $current | where $it != ''
}

def expand-import []: string -> list<string> {
    let import = $in
    let group = ($import | parse --regex '^(?<prefix>[^{]*)\{(?<body>.*)\}$')
    if ($group | is-empty) {
        return [$import]
    }
    ($group.0.body
        | split-group
        | each {|item| $item | expand-import | each {|path| $"($group.0.prefix)($path)" } }
        | flatten)
}

def imports [parent: string]: string -> list<string> {
    let code = ($in | str replace --all --regex '(?m)//.*$' '')
    let grouped = ($code
        | parse --regex '(?s)\buse\s+(?<path>(?:crate|super)::[^;]*);'
        | get path
        | str replace --all --regex '\s+(?:as\s+\w+)?' ''
        | each { expand-import }
        | flatten)
    let inline = ($code | parse --regex '\b(?<path>(?:crate|super)(?:::\w+)+)' | get path)
    let base = if $parent == '' { '' } else { $"($parent)/" }
    ([$grouped $inline]
        | flatten
        | str replace --all '::' '/'
        | each {|path|
            if ($path | str starts-with 'super/') {
                $path | str replace --regex '^super/' $base
            } else {
                $path | str replace --regex '^crate/' ''
            }
        }
        | uniq)
}

def resolve [modules: list<string>]: string -> list<string> {
    let import = $in
    $modules | where $import == $it or ($import | str starts-with $"($it)/") | sort-by { str length } | last 1
}

def rust-dependencies [source: path]: nothing -> table {
    let files = (glob ($source | path join '**/*.rs') | sort)
    let modules = ($files | each { module-name $source })
    ($files
        | each {|file|
            let name = ($file | module-name $source)
            let parent = ($name | path dirname)
            let calls = (open --raw $file
                | imports $parent
                | each { resolve $modules }
                | flatten
                | uniq
                | where $it != $name)
            {name: $name, calls: $calls}
        })
}

def gleam-dependencies [source: path]: nothing -> table {
    (glob ($source | path join '**/*.gleam')
        | sort
        | each {|file|
            let name = ($file | path relative-to $source | str replace --regex '\.gleam$' '')
            let calls = (open --raw $file
                | parse --regex '(?m)^\s*import\s+(?<module>[\w/]+)'
                | get module)
            {name: $name, calls: $calls}
        })
}

def without-leaves []: table -> table {
    let graph = $in
    let kept = ($graph
        | update calls {|module| $module.calls | where $it in $graph.name }
        | where ($it.calls | is-not-empty))
    if ($kept | length) == ($graph | length) { $kept } else { $kept | without-leaves }
}

def follow-cycle [graph: table, trail: list<string>]: nothing -> list<string> {
    let next = ($graph | where name == ($trail | last) | first | get calls | first)
    if $next in $trail {
        return ($trail | skip until {|name| $name == $next } | append $next)
    }
    follow-cycle $graph ($trail | append $next)
}

def cycle-violations [source: path]: table -> list<string> {
    let cyclic = ($in | without-leaves)
    if ($cyclic | is-empty) {
        return []
    }
    let start = ($cyclic | get name | first)
    let cycle = (follow-cycle $cyclic [$start] | str join ' -> ')
    [$"($source): dependency cycle: ($cycle)"]
}

# Check that each layer only calls the layers it depends on and that no modules form a cycle
def main [
    source: path # application Rust sources containing the layer folders
    ...roots: path # Gleam runtime Rust sources followed by Gleam extension sources
]: nothing -> nothing {
    assert equal ($roots | length) 2 'Provide the runtime and extension source directories'
    let runtime = $roots.0
    let extensions = $roots.1
    let layers = ($LAYERS
        | items {|name, rule| {root: ($source | path join $name | path expand), name: $name, rule: $rule} }
        | where ($it.root | path exists)
        | each { layer-violations }
        | flatten)
    let violations = [
        ...(entrypoint-violations ($source | path join main.rs))
        ...$layers
        ...(rust-dependencies ($source | path expand --strict) | cycle-violations $source)
        ...(rust-dependencies ($runtime | path expand --strict) | cycle-violations $runtime)
        ...(gleam-dependencies ($extensions | path expand --strict) | cycle-violations $extensions)
    ]
    if ($violations | is-not-empty) {
        for violation in $violations {
            log error $violation
        }
        exit 1
    }
    log ok "layers only call the layers they depend on"
}
