use lib/log.nu

const RENDERERS = [capabilities/render.rs capabilities/layout.rs capabilities/highlight.rs]
const INPUT = [runtime/events.rs capabilities/input.rs]
const RULES = [
    [name pattern];
    [tool-schema '"(?:parameters|additionalProperties|description)"\s*:|\bcall\.name\s*==\s*"']
    [provider-wire '"(?:response\.(?:completed|output_text|failed)|codex\.rate_limits|function_call_output|x-codex-(?:primary|secondary))']
    [worker-policy 'workers::command\([^)]*"worker|(?:worker|route)\s*==\s*"spawn"|"(?:checkpoint spawn|notice worker)']
    [job-dispatch 'jobs::(?:list|status|stop|execute)\(|Request::StartBatch|"start_batch"|Command::StopJob\s*==']
    [job-delivery '\b(?:job\.notify|jobs\.batches|notify_on_exit)\b|"(?:Batch \{|Background jobs finished|No background jobs|Unknown job |No running job |Eight jobs already|Job launch failed|Job \{[^"]*\[)']
    [context-budget '\b(?:400_?000|BUDGET)\b']
    [feedback '"(?:Instructions reloaded|Cannot resume:|Finish pending messages|Paused at the request limit|Choose a completed turn)']
    [keybinding '\bKeyCode::(?:Char\(\x27|Enter|Esc|Tab|BackTab|F\(\d|PageUp|PageDown|Home|End|Up|Down|Left|Right|Backspace|Delete)']
    [command '"/[a-z][a-z0-9_-]*"|\b(?:command|draft|route)\s*(?:==|!=)\s*"']
    [command-arm '"[a-z][\w-]*"\s*=>']
    [ui-text '(?:\b(?:Line|Span|Paragraph|Text)::(?:raw|from|styled|new)|\.(?:title|title_bottom|push_span)|transcript::text)\([^";]*"[^"\n]*[A-Za-z\\]|"(?:Press |Usage: /|No active |Working\b)']
    [color '\bColor::(?:[A-Z]\w*)|\.(?:red|blue|yellow|green|cyan|magenta|black|white|gray|dark_gray|light_\w+)\(\)']
    [layout '\b(?:Layout|Constraint|Padding|Margin|Alignment|BorderType)::|\bMargin\s*\{|\bfill\(&mut lines,']
    [widget '\b(?:Paragraph|Block|List|Table|Tabs|Scrollbar|Gauge)::(?:new|default|bordered)|\.render_(?:stateful_)?widget\(']
    [tool-view '\b(?:label|name|tool|tool_name)\s*(?:==|!=)\s*"|\.get\("(?:command|commands|source|paths|stdout|stderr)"\)|\brender_(?:shell|codemode|background|tool)\(']
]

def rules-for [file: string, text: string]: nothing -> table {
    let ui = ($text =~ '\bratatui\b|\btranscript::|\b(?:Span|Line|Paragraph|Block)::|\brender_\w+\(')
    $RULES | where (match $it.name {
        keybinding => ($file not-in $INPUT)
        command-arm => ($text =~ '\bmatch\s+(?:command|route|draft|words)\b')
        tool-view => $ui
        layout | widget => ($file not-in $RENDERERS)
        _ => true
    })
}

def inspect-file [source: path, file: path]: nothing -> list<record> {
    let relative = ($file | path relative-to $source)
    let text = (open --raw $file)
    let rules = (rules-for $relative $text)
    let pattern = ($rules.pattern | str join '|')
    mut scope = 'module'
    mut findings = []
    for row in ($text | lines | enumerate | where item =~ '\bfn\s+\w+|^\}' or item =~ $pattern) {
        let code = ($row.item | str trim)
        if ($code | str starts-with '//') { continue }
        if $row.item == '}' { $scope = 'module' }
        let function = ($code | parse --regex '^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?<name>\w+)')
        if ($function | is-not-empty) { $scope = $function.0.name }
        for rule in ($rules | where $code =~ $it.pattern) {
            let id = $"($relative) ($scope) ($rule.name) ($code)"
            let location = $"($relative):($row.index + 1)"
            $findings ++= [
                {id: $id, location: $location}
            ]
        }
    }
    $findings
}

export def findings [source: path]: nothing -> list<record> {
    let root = ($source | path expand --strict)
    glob ($root | path join '**/*.rs') | sort | each {|file| inspect-file $root $file } | flatten
}

def main [
    source: path # Rust source directory
]: nothing -> nothing {
    let current = (findings $source)
    for row in $current {
        log error $"($row.location): Rust policy: ($row.id)"
    }
    if ($current | is-not-empty) { exit 1 }
    log ok "Rust–Gleam boundary: no findings"
}
