use std/assert

def worktree-path [name: string]: nothing -> string {
    assert equal (pwd | path basename) 'main' 'Run this recipe from the main worktree.'
    assert equal (^git branch --show-current) 'main' 'Check out main first.'
    assert ($name != 'main' and $name =~ '^[a-z0-9]+(-[a-z0-9]+)*$') 'Use a lowercase feature name separated by hyphens.'
    $"../($name)"
}

def "main add" [
    name: string # New branch and worktree name
    base: string # Start from local or remote main
]: nothing -> nothing {
    let path = (worktree-path $name)
    assert ($base in [local remote]) 'Choose local or remote as the worktree base.'
    assert ('PLAN.md' | path exists) 'Create PLAN.md in main first.'
    let start = if $base == 'remote' {
        ^git fetch origin refs/heads/main:refs/remotes/origin/main
        'refs/remotes/origin/main'
    } else {
        'refs/heads/main'
    }
    ^git worktree add --no-track -b $name $path $start
    cd $path
    ^ln --symbolic ../main/PLAN.md PLAN.md
    ^just setup
}

def worktree-head [name: string]: nothing -> string {
    cd (worktree-path $name)
    assert equal (^git branch --show-current) $name 'The worktree branch must match its name.'
    assert ((^git status --porcelain) | is-empty) 'Commit or stash the worktree changes first.'
    ^git rev-parse HEAD
}

def delete-remote-branch [branch: string, head: string]: nothing -> nothing {
    let remote = (^git ls-remote --branches origin $branch)
    if ($remote | is-not-empty) {
        ^git push $"--force-with-lease=($branch):($head)" --delete origin $branch
    }
}

def remove-worktree [name: string, delete_remote: bool]: nothing -> nothing {
    let head = (worktree-head $name)
    let merged = (^git log refs/heads/main --fixed-strings
        --grep $"Worktree-Head: ($head)"
        '--format=%(trailers:key=Worktree-Head,valueonly)')
    assert (($merged | is-not-empty) and $head in ($merged | lines)) 'Squash the current worktree commit into main first.'
    let branch = $"refs/heads/($name)"
    if $delete_remote {
        delete-remote-branch $branch $head
    }
    ^git worktree remove $"../($name)"
    ^git update-ref -d $branch $head
}

def "main merge" [
    name: string # Worktree to merge
    title: string # Squash commit message
    --delete-remote # Delete the matching branch on origin
]: nothing -> nothing {
    let head = (worktree-head $name)
    assert ((^git status --porcelain) | is-empty) 'Commit or stash main changes first.'
    ^git merge --squash --ff-only $head
    ^git commit --message $title --trailer $"Worktree-Head: ($head)"
    remove-worktree $name $delete_remote
}

def "main remove" [
    name: string # Merged worktree to remove
    --delete-remote # Delete the matching branch on origin
]: nothing -> nothing {
    remove-worktree $name $delete_remote
}

def main []: nothing -> nothing {
    let trees = (^git worktree list --porcelain)
    let paths = ($trees
        | split row "\n\n"
        | where $it !~ '\nbare\b'
        | parse --regex '^worktree (?<path>[^\n]+)'
        | get path)
    for path in $paths {
        print $path
        cd $path
        ^git --no-optional-locks status --short --branch
    }
}
