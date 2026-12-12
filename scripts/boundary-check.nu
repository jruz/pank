use lib/log.nu

const RENDERERS = [capabilities/render.rs capabilities/layout.rs capabilities/highlight.rs]
const INPUT = [runtime/events.rs capabilities/input.rs]
const RULES = [
    [name pattern];
    [keybinding '\bKeyCode::(?:Char\(\x27|Enter|Esc|Tab|BackTab|F\(\d|PageUp|PageDown|Home|End|Up|Down|Left|Right|Backspace|Delete)']
    [command '"/[a-z][a-z0-9_-]*"|\b(?:command|draft|route)\s*(?:==|!=)\s*"']
    [command-arm '"[a-z][\w-]*"\s*=>']
    [ui-text '(?:\b(?:Line|Span|Paragraph|Text)::(?:raw|from|styled|new)|\.(?:title|title_bottom|push_span)|transcript::text)\([^";]*"[^"\n]*[A-Za-z\\]|"(?:Press |Usage: /|No active |Working\b)']
    [color '\bColor::(?:[A-Z]\w*)|\.(?:red|blue|yellow|green|cyan|magenta|black|white|gray|dark_gray|light_\w+)\(\)']
    [layout '\b(?:Layout|Constraint|Padding|Margin|Alignment|BorderType)::|\bMargin\s*\{|\bfill\(&mut lines,']
    [widget '\b(?:Paragraph|Block|List|Table|Tabs|Scrollbar|Gauge)::(?:new|default|bordered)|\.render_(?:stateful_)?widget\(']
    [tool-view '\b(?:label|name|tool|tool_name)\s*(?:==|!=)\s*"|\.get\("(?:command|commands|source|paths|stdout|stderr)"\)|\brender_(?:shell|codemode|background|tool)\(']
]

def rules-for [file: string, text: string] {
    let ui = ($text =~ '\bratatui\b|\btranscript::|\b(?:Span|Line|Paragraph|Block)::|\brender_\w+\(')
    $RULES | where {|rule|
        match $rule.name {
            keybinding => ($file not-in $INPUT)
            command-arm => ($text =~ '\bmatch\s+(?:command|route|draft|words)\b')
            tool-view => $ui
            layout | widget => ($file not-in $RENDERERS)
            _ => true
        }
    }
}

def inspect-file [source: path, file: path] {
    let relative = ($file | path relative-to $source)
    let text = (open --raw $file)
    let rules = (rules-for $relative $text)
    let pattern = ($rules.pattern | str join '|')
    mut scope = 'module'
    mut findings = []
    for row in ($text | lines | enumerate | where {|row| $row.item =~ '\bfn\s+\w+|^\}' or $row.item =~ $pattern }) {
        let code = ($row.item | str trim)
        if ($code | str starts-with '//') { continue }
        if $row.item == '}' { $scope = 'module' }
        let function = ($code | parse --regex '^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?<name>\w+)')
        if ($function | is-not-empty) { $scope = $function.0.name }
        for rule in ($rules | where {|rule| $code =~ $rule.pattern }) {
            let id = $"($relative) ($scope) ($rule.name) ($code)"
            $findings = ($findings | append {id: $id, location: $"($relative):($row.index + 1)"})
        }
    }
    $findings
}

export def findings [source: path] {
    let root = ($source | path expand --strict)
    glob ($root | path join '**/*.rs') | sort | each {|file| inspect-file $root $file } | flatten
}

def main [source: path, baseline: path, --prune] {
    let current = (findings $source)
    let expected = (open --raw $baseline | lines | group-by {|id| $id })
    let actual = ($current | group-by id)
    mut errors = []
    for id in ($actual | columns) {
        let allowed = ($expected | get --optional $id | length)
        for row in ($actual | get $id | skip $allowed) {
            $errors = ($errors | append $"($row.location): new Rust policy: ($id)")
        }
    }
    if ($errors | is-not-empty) {
        for message in $errors { log error $message }
        exit 1
    }
    let count = ($expected | values | flatten | length) - ($current | length)
    if $count > 0 {
        if not $prune {
            log error $"Remove ($count) resolved policy entries with just rust::boundary-prune"
            exit 1
        }
        $current | each {|row| $row.id } | sort | str join (char nl) | save --force $baseline
    }
    log ok $"Rust–Scheme boundary: ($current | length) existing findings, no additions"
}
