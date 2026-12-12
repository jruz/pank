use std/assert

def check [source: string, --renderer] {
    const CHECKER = path self boundary-check.nu
    let root = (mktemp --directory)
    let src = ($root | path join src)
    mkdir ($src | path join capabilities)
    let name = if $renderer { 'capabilities/render.rs' } else { 'view.rs' }
    $source | save ($src | path join $name)
    let result = (^$nu.current-exe $CHECKER $src | complete)
    rm --recursive $root
    $result
}

def test-policy-rules [] {
    let source = [
        'fn render_card() {'
        'let key = KeyCode::Enter;'
        'let schema = json!({"parameters":{}});'
        'let event = "response.completed";'
        'workers::command(&screen.workers, "worker-steer", args);'
        'jobs::stop(&screen.jobs, id).await;'
        'if job.notify { notify(job); }'
        'let tokens = 400_000;'
        'let notice = "Cannot resume: invalid";'
        'let action = "/review";'
        'let text = Line::from("Working");'
        'let color = Color::Red;'
        'let row = Layout::horizontal(widths);'
        'frame.render_widget(widget, rect);'
        'if entry.label == "shell" { show(entry); }'
        '}'
    ] | str join (char nl)
    let result = (check $source)
    assert equal $result.exit_code 1
    for rule in [keybinding command ui-text color layout widget tool-view tool-schema provider-wire context-budget feedback worker-policy job-dispatch job-delivery] {
        assert str contains $result.stderr $"view.rs render_card ($rule) "
    }
}

def test-capability-rendering [] {
    let source = 'fn draw() { frame.render_widget(Paragraph::new(content), area); }'
    let result = (check $source --renderer)
    assert equal $result.exit_code 0
}

def test-every-occurrence [] {
    let original = 'let key = KeyCode::Enter;'
    let result = (check $"($original)\n($original)")
    assert equal $result.exit_code 1
    assert str contains $result.stderr 'view.rs:1'
    assert str contains $result.stderr 'view.rs:2'
}
