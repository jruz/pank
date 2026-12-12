use std/assert

def check [source: string, baseline: string, --prune, --renderer] {
    const CHECKER = path self boundary-check.nu
    let root = (mktemp --directory)
    let src = ($root | path join src)
    mkdir ($src | path join capabilities)
    let name = if $renderer { 'capabilities/render.rs' } else { 'view.rs' }
    $source | save ($src | path join $name)
    let file = ($root | path join baseline)
    $baseline | save $file
    let flags = if $prune { [--prune] } else { [] }
    let result = (^$nu.current-exe $CHECKER $src $file ...$flags | complete)
    let remaining = (open --raw $file)
    rm --recursive $root
    $result | insert remaining $remaining
}

def test-policy-rules [] {
    let source = [
        'fn render_card() {'
        'let key = KeyCode::Enter;'
        'let action = "/review";'
        'let text = Line::from("Working");'
        'let color = Color::Red;'
        'let row = Layout::horizontal(widths);'
        'frame.render_widget(widget, rect);'
        'if entry.label == "shell" { show(entry); }'
        '}'
    ] | str join (char nl)
    let result = (check $source '')
    assert equal $result.exit_code 1
    for rule in [keybinding command ui-text color layout widget tool-view] {
        assert str contains $result.stderr $"view.rs render_card ($rule) "
    }
}

def test-capability-rendering [] {
    let source = 'fn draw() { frame.render_widget(Paragraph::new(content), area); }'
    let result = (check $source '' --renderer)
    assert equal $result.exit_code 0
}

def test-identity-ratchet [] {
    let original = 'let key = KeyCode::Enter;'
    let baseline = $"view.rs module keybinding ($original)"
    let same = (check $"\n($original)" $baseline)
    assert equal $same.exit_code 0
    let changed = (check 'let key = KeyCode::Esc;' $baseline --prune)
    assert equal $changed.exit_code 1
    assert str contains $changed.stderr 'KeyCode::Esc'
    assert equal $changed.remaining $baseline
    let duplicate = (check $"($original)\n($original)" $baseline)
    assert equal $duplicate.exit_code 1
    let stale = (check 'fn main() {}' $baseline)
    assert equal $stale.exit_code 1
    let pruned = (check 'fn main() {}' $baseline --prune)
    assert equal $pruned.exit_code 0
    assert equal $pruned.remaining ''
}
